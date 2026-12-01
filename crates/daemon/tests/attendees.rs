//! T069: attendees from both providers and back (FR-020, FR-021, contracts/providers.md).

mod support;

use std::sync::{Arc, Mutex};

use astro_core::model::{
    Attendee, Calendar, ChangeScope, Event, EventDraft, EventKind, EventSyncState, EventTime,
    Provider as ProviderKind, Response,
};
use astro_core::store::Store;
use astro_daemon::http::Http;
use astro_daemon::provider::google::GoogleCalendar;
use astro_daemon::provider::msgraph::MsGraph;
use astro_daemon::provider::{Provider, Target, Write};
use astro_daemon::sync::Engine;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use mockito::Matcher;
use serde_json::json;
use support::fake_provider::{FakeProvider, batch, cal, remote};
use support::{Notices, StaticTokens, db_with_account};

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn calendar() -> Calendar {
    Calendar {
        id: 1,
        account_id: 1,
        remote_id: "c1".to_owned(),
        name: "Calendar".to_owned(),
        provider_color: "#000000".to_owned(),
        color_override: None,
        visible: true,
        writable: true,
        default_reminders: None,
        sync_cursor: None,
        window_start: None,
        window_end: None,
    }
}

fn find<'a>(list: &'a [Attendee], email: &str) -> &'a Attendee {
    list.iter()
        .find(|a| a.email == email)
        .unwrap_or_else(|| panic!("no attendee {email}"))
}

#[test]
fn graph_attendees_map_address_name_answer_and_organizer() {
    let mut server = mockito::Server::new();
    let _event = server
        .mock("GET", "/me/events/e1")
        .with_body(
            json!({
                "id": "e1", "type": "singleInstance", "subject": "Review", "isAllDay": false,
                "start": {"dateTime": "2026-12-03T09:00:00.0000000", "timeZone": "UTC"},
                "end": {"dateTime": "2026-12-03T10:00:00.0000000", "timeZone": "UTC"},
                "organizer": {"emailAddress": {"address": "boss@example.com", "name": "Boss"}},
                "attendees": [
                    {"emailAddress": {"address": "boss@example.com", "name": "Boss"},
                     "status": {"response": "organizer"}, "type": "required"},
                    {"emailAddress": {"address": "ann@example.com", "name": "Ann"},
                     "status": {"response": "tentativelyAccepted"}, "type": "required"},
                    {"emailAddress": {"address": "bob@example.com"},
                     "status": {"response": "notResponded"}, "type": "optional"}
                ]
            })
            .to_string(),
        )
        .create();
    let graph = MsGraph::with_base(Http::new(), &server.url());
    let event = graph.get_event("tok", &calendar(), "e1").unwrap().unwrap();
    let ann = find(&event.attendees, "ann@example.com");
    assert_eq!(ann.name.as_deref(), Some("Ann"));
    assert_eq!(ann.response, Response::Tentative);
    assert!(!ann.is_organizer);
    assert_eq!(
        find(&event.attendees, "bob@example.com").response,
        Response::NeedsAction
    );
    assert!(find(&event.attendees, "boss@example.com").is_organizer);
    assert_eq!(
        event.event.organizer_email.as_deref(),
        Some("boss@example.com")
    );
}

#[test]
fn google_attendees_map_self_and_organizer_flags() {
    let mut server = mockito::Server::new();
    let _event = server
        .mock("GET", "/calendars/c1/events/e1")
        .with_body(
            json!({
                "id": "e1", "status": "confirmed", "summary": "Review",
                "start": {"dateTime": "2026-12-03T09:00:00Z"},
                "end": {"dateTime": "2026-12-03T10:00:00Z"},
                "organizer": {"email": "boss@example.com"},
                "attendees": [
                    {"email": "boss@example.com", "organizer": true, "responseStatus": "accepted"},
                    {"email": "me@gmail.com", "self": true, "responseStatus": "declined",
                     "displayName": "Me"}
                ]
            })
            .to_string(),
        )
        .create();
    let google = GoogleCalendar::with_base(Http::new(), &server.url());
    let event = google.get_event("tok", &calendar(), "e1").unwrap().unwrap();
    let me = find(&event.attendees, "me@gmail.com");
    assert!(me.is_self && !me.is_organizer);
    assert_eq!(me.name.as_deref(), Some("Me"));
    assert_eq!(me.response, Response::Declined);
    assert!(find(&event.attendees, "boss@example.com").is_organizer);
    assert_eq!(event.event.my_response, Response::Declined);
}

#[test]
fn the_account_address_is_marked_as_self_for_microsoft() {
    // Graph does not flag the user's own entry; the daemon knows the account's address.
    let (path, account) = db_with_account(ProviderKind::Microsoft);
    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    let mut invited = remote(
        "e1",
        "Review",
        "2026-12-16T09:00:00Z",
        "2026-12-16T10:00:00Z",
    );
    invited.attendees = vec![
        Attendee {
            email: "USER@example.com".to_owned(),
            name: None,
            response: Response::Accepted,
            is_self: false,
            is_organizer: false,
        },
        Attendee {
            email: "ann@example.com".to_owned(),
            name: None,
            response: Response::None,
            is_self: false,
            is_organizer: false,
        },
    ];
    fake.push("work", Ok(batch(vec![invited], &[], "c1", true)));
    let now = Arc::new(Mutex::new(
        "2026-12-15T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let engine = Engine::new(
        path.clone(),
        Arc::new(StaticTokens),
        Notices::default().sink(),
    )
    .with_provider(ProviderKind::Microsoft, fake)
    .with_clock(Arc::new(move || *now.lock().unwrap()), TimeZone::UTC);
    engine.sync_account(account).unwrap();

    let store = Store::open(&path).unwrap();
    let event = store.events_in_period(
        jiff::civil::date(2026, 12, 16),
        jiff::civil::date(2026, 12, 17),
        &TimeZone::UTC,
    );
    let event = &event.unwrap()[0];
    let attendees = store.attendees(event.id).unwrap();
    assert!(find(&attendees, "USER@example.com").is_self);
    assert!(!find(&attendees, "ann@example.com").is_self);
}

fn target_with_ann() -> Target {
    Target {
        event: Event {
            id: 7,
            calendar_id: 1,
            remote_id: Some("e1".to_owned()),
            kind: EventKind::Single,
            series_remote_id: None,
            original_start: None,
            title: "Review".to_owned(),
            all_day: false,
            start: at("2026-12-03T09:00:00Z"),
            end: at("2026-12-03T10:00:00Z"),
            time_zone: None,
            location: String::new(),
            description: String::new(),
            recurrence: None,
            organizer_email: Some("me@example.com".to_owned()),
            my_response: Response::Organizer,
            reminder_minutes: None,
            etag: Some("\"e1\"".to_owned()),
            sync_state: EventSyncState::Synced,
        },
        master: None,
        attendees: vec![Attendee {
            email: "ann@example.com".to_owned(),
            name: Some("Ann".to_owned()),
            response: Response::Accepted,
            is_self: false,
            is_organizer: false,
        }],
        etag: Some("\"e1\"".to_owned()),
    }
}

fn add_bob() -> Write {
    Write::Update {
        target: target_with_ann(),
        scope: ChangeScope::None,
        draft: EventDraft {
            title: "Review".to_owned(),
            all_day: false,
            start: at("2026-12-03T09:00:00Z"),
            end: at("2026-12-03T10:00:00Z"),
            time_zone: None,
            location: String::new(),
            description: String::new(),
            repeat: None,
            attendees: vec!["ann@example.com".to_owned(), "bob@example.com".to_owned()],
        },
    }
}

#[test]
fn adding_a_guest_sends_the_full_list_to_graph() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/me/events/e1")
        .match_body(Matcher::PartialJson(json!({
            "attendees": [
                {"emailAddress": {"address": "ann@example.com", "name": "Ann"}},
                {"emailAddress": {"address": "bob@example.com"}}
            ]
        })))
        .with_body(
            json!({
                "id": "e1", "type": "singleInstance", "subject": "Review",
                "start": {"dateTime": "2026-12-03T09:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-12-03T10:00:00", "timeZone": "UTC"}
            })
            .to_string(),
        )
        .create();
    MsGraph::with_base(Http::new(), &server.url())
        .write("tok", &calendar(), &add_bob())
        .unwrap();
    mock.assert();
}

#[test]
fn adding_a_guest_sends_the_full_list_to_google_with_send_updates() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/calendars/c1/events/e1")
        .match_query(Matcher::UrlEncoded("sendUpdates".into(), "all".into()))
        .match_body(Matcher::PartialJson(json!({
            "attendees": [
                {"email": "ann@example.com", "responseStatus": "accepted"},
                {"email": "bob@example.com"}
            ]
        })))
        .with_body(
            json!({
                "id": "e1", "status": "confirmed", "summary": "Review",
                "start": {"dateTime": "2026-12-03T09:00:00Z"},
                "end": {"dateTime": "2026-12-03T10:00:00Z"}
            })
            .to_string(),
        )
        .create();
    GoogleCalendar::with_base(Http::new(), &server.url())
        .write("tok", &calendar(), &add_bob())
        .unwrap();
    mock.assert();
}
