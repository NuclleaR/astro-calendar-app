//! T068: answers to invitations (FR-019, research R10, contracts/providers.md `respond`).

mod support;

use std::sync::{Arc, Mutex};

use astro_core::model::{
    Attendee, Calendar, ChangeOp, Event, EventKind, EventSyncState, EventTime, NewEvent,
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
use support::fake_provider::{FakeProvider, cal};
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

fn invitation() -> Target {
    Target {
        event: Event {
            id: 7,
            calendar_id: 1,
            remote_id: Some("inv1".to_owned()),
            kind: EventKind::Single,
            series_remote_id: None,
            original_start: None,
            title: "Planning".to_owned(),
            all_day: false,
            start: at("2026-12-03T09:00:00Z"),
            end: at("2026-12-03T10:00:00Z"),
            time_zone: None,
            location: String::new(),
            description: String::new(),
            recurrence: None,
            organizer_email: Some("boss@example.com".to_owned()),
            my_response: Response::NeedsAction,
            reminder_minutes: None,
            etag: Some("\"e1\"".to_owned()),
            sync_state: EventSyncState::Synced,
        },
        master: None,
        attendees: vec![Attendee {
            email: "me@example.com".to_owned(),
            name: None,
            response: Response::NeedsAction,
            is_self: true,
            is_organizer: false,
        }],
        etag: Some("\"e1\"".to_owned()),
    }
}

fn respond(response: Response) -> Write {
    Write::Respond {
        target: invitation(),
        response,
        self_email: "me@example.com".to_owned(),
    }
}

#[test]
fn graph_accepts_and_declines_with_send_response() {
    let mut server = mockito::Server::new();
    let accept = server
        .mock("POST", "/me/events/inv1/accept")
        .match_header("authorization", "Bearer tok")
        .match_body(Matcher::PartialJson(json!({"sendResponse": true})))
        .with_status(202)
        .create();
    let decline = server
        .mock("POST", "/me/events/inv1/decline")
        .match_body(Matcher::PartialJson(json!({"sendResponse": true})))
        .with_status(202)
        .create();
    let graph = MsGraph::with_base(Http::new(), &server.url());
    assert_eq!(
        graph.write("tok", &calendar(), &respond(Response::Accepted)),
        Ok(None)
    );
    assert_eq!(
        graph.write("tok", &calendar(), &respond(Response::Declined)),
        Ok(None)
    );
    accept.assert();
    decline.assert();
}

#[test]
fn google_patches_only_the_own_attendee_with_send_updates() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/calendars/c1/events/inv1")
        .match_query(Matcher::UrlEncoded("sendUpdates".into(), "all".into()))
        .match_body(Matcher::Json(json!({
            "attendeesOmitted": true,
            "attendees": [{"email": "me@example.com", "responseStatus": "accepted"}]
        })))
        .with_body(
            json!({
                "id": "inv1", "status": "confirmed", "summary": "Planning", "etag": "\"e2\"",
                "start": {"dateTime": "2026-12-03T09:00:00Z"},
                "end": {"dateTime": "2026-12-03T10:00:00Z"}
            })
            .to_string(),
        )
        .create();
    let google = GoogleCalendar::with_base(Http::new(), &server.url());
    let remote = google
        .write("tok", &calendar(), &respond(Response::Accepted))
        .unwrap();
    mock.assert();
    assert_eq!(remote.unwrap().event.etag.as_deref(), Some("\"e2\""));
}

#[test]
fn an_accepted_answer_updates_my_response() {
    let (path, account) = db_with_account(ProviderKind::Microsoft);
    let store = Store::open(&path).unwrap();
    let calendar = store.upsert_calendar(account, &cal("work")).unwrap();
    let mut event = NewEvent::timed(
        Some("inv1".to_owned()),
        EventKind::Single,
        "Planning",
        at("2026-12-16T09:00:00Z"),
        at("2026-12-16T10:00:00Z"),
    );
    event.my_response = Response::NeedsAction;
    event.organizer_email = Some("boss@example.com".to_owned());
    let event = store.upsert_event(calendar, &event).unwrap();
    let change = store.queue_respond(event, Response::Declined).unwrap();
    assert_eq!(
        store.pending_change(change).unwrap().unwrap().op,
        ChangeOp::Respond
    );

    let fake = Arc::new(FakeProvider::with_calendars(vec![cal("work")]));
    let now = Arc::new(Mutex::new(
        "2026-12-15T10:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let engine = Engine::new(
        path.clone(),
        Arc::new(StaticTokens),
        Notices::default().sink(),
    )
    .with_provider(ProviderKind::Microsoft, fake.clone())
    .with_clock(Arc::new(move || *now.lock().unwrap()), TimeZone::UTC);
    assert_eq!(engine.push_account(account), Ok(1));

    let Write::Respond {
        response,
        self_email,
        ..
    } = &fake.writes()[0]
    else {
        panic!("a respond write")
    };
    assert_eq!(*response, Response::Declined);
    assert_eq!(self_email, "user@example.com", "the account's own address");
    let stored = store.event(event).unwrap().unwrap();
    assert_eq!(stored.my_response, Response::Declined);
    assert_eq!(stored.sync_state, EventSyncState::Synced);
    assert!(store.pending_changes(account).unwrap().is_empty());
}
