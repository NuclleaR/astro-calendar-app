//! T058: Google Calendar writes against mockito (contracts/providers.md, research R10).

use astro_core::model::{
    Attendee, Calendar, ChangeScope, Event, EventDraft, EventKind, EventSyncState, EventTime,
    Repeat, Response,
};
use astro_daemon::http::Http;
use astro_daemon::provider::google::GoogleCalendar;
use astro_daemon::provider::{Provider, ProviderError, Target, Write};
use jiff::Timestamp;
use mockito::Matcher;
use serde_json::json;

fn google(server: &mockito::Server) -> GoogleCalendar {
    GoogleCalendar::with_base(Http::new(), &server.url())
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

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

/// 11:00–12:00 in Kyiv on 3 December 2026 (09:00–10:00 UTC).
fn draft(title: &str) -> EventDraft {
    EventDraft {
        title: title.to_owned(),
        all_day: false,
        start: at("2026-12-03T09:00:00Z"),
        end: at("2026-12-03T10:00:00Z"),
        time_zone: Some("Europe/Kyiv".to_owned()),
        location: "Room 1".to_owned(),
        description: "Notes".to_owned(),
        repeat: None,
        attendees: Vec::new(),
    }
}

fn event(remote_id: &str, kind: EventKind, start: &str, end: &str, etag: &str) -> Event {
    Event {
        id: 7,
        calendar_id: 1,
        remote_id: Some(remote_id.to_owned()),
        kind,
        series_remote_id: None,
        original_start: None,
        title: "Old".to_owned(),
        all_day: false,
        start: at(start),
        end: at(end),
        time_zone: Some("Europe/Kyiv".to_owned()),
        location: String::new(),
        description: String::new(),
        recurrence: None,
        organizer_email: Some("me@gmail.com".to_owned()),
        my_response: Response::Organizer,
        reminder_minutes: None,
        etag: Some(etag.to_owned()),
        sync_state: EventSyncState::Synced,
    }
}

fn single() -> Target {
    Target {
        event: event(
            "e1",
            EventKind::Single,
            "2026-12-02T09:00:00Z",
            "2026-12-02T10:00:00Z",
            "\"etag-e1\"",
        ),
        master: None,
        attendees: Vec::new(),
        etag: Some("\"etag-e1\"".to_owned()),
    }
}

/// The occurrence on Thursday 10 December of a weekly series that started on 26 November.
fn occurrence() -> Target {
    let mut master = event(
        "m1",
        EventKind::Master,
        "2026-11-26T08:00:00Z",
        "2026-11-26T09:00:00Z",
        "\"etag-m1\"",
    );
    master.recurrence = Some(r#"["RRULE:FREQ=WEEKLY;BYDAY=TH;COUNT=20"]"#.to_owned());
    let mut occurrence = event(
        "m1_20261210T080000Z",
        EventKind::Occurrence,
        "2026-12-10T08:00:00Z",
        "2026-12-10T09:00:00Z",
        "\"etag-o10\"",
    );
    occurrence.series_remote_id = Some("m1".to_owned());
    occurrence.original_start = Some(at("2026-12-10T08:00:00Z"));
    Target {
        event: occurrence,
        master: Some(master),
        attendees: Vec::new(),
        etag: Some("\"etag-o10\"".to_owned()),
    }
}

fn reply(id: &str) -> String {
    json!({
        "id": id, "status": "confirmed", "summary": "Lunch", "etag": "\"new\"",
        "start": {"dateTime": "2026-12-03T11:00:00+02:00", "timeZone": "Europe/Kyiv"},
        "end": {"dateTime": "2026-12-03T12:00:00+02:00", "timeZone": "Europe/Kyiv"}
    })
    .to_string()
}

fn send_updates() -> Matcher {
    Matcher::UrlEncoded("sendUpdates".into(), "all".into())
}

#[test]
fn create_inserts_with_send_updates_and_the_zone() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/calendars/c1/events")
        .match_query(send_updates())
        .match_header("authorization", "Bearer tok")
        .match_body(Matcher::PartialJson(json!({
            "summary": "Lunch",
            "location": "Room 1",
            "description": "Notes",
            "start": {"dateTime": "2026-12-03T11:00:00+02:00", "timeZone": "Europe/Kyiv"},
            "end": {"dateTime": "2026-12-03T12:00:00+02:00", "timeZone": "Europe/Kyiv"}
        })))
        .with_body(reply("new1"))
        .create();
    let remote = google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Create {
                draft: draft("Lunch"),
            },
        )
        .unwrap()
        .expect("the created event");
    mock.assert();
    assert_eq!(remote.event.remote_id.as_deref(), Some("new1"));
    assert_eq!(remote.event.etag.as_deref(), Some("\"new\""));
}

#[test]
fn a_recurring_create_sends_an_rrule() {
    let mut server = mockito::Server::new();
    let mut weekly = draft("Weekly");
    weekly.repeat = Some(Repeat::Weekly);
    let mock = server
        .mock("POST", "/calendars/c1/events")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(
            json!({"recurrence": ["RRULE:FREQ=WEEKLY"]}),
        ))
        .with_body(reply("new2"))
        .create();
    google(&server)
        .write("tok", &calendar(), &Write::Create { draft: weekly })
        .unwrap();
    mock.assert();
}

#[test]
fn an_all_day_create_sends_dates() {
    let mut server = mockito::Server::new();
    let mut day = draft("Holiday");
    day.all_day = true;
    day.start = EventTime::Date("2026-12-24".parse().unwrap());
    day.end = EventTime::Date("2026-12-26".parse().unwrap());
    day.time_zone = None;
    let mock = server
        .mock("POST", "/calendars/c1/events")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({
            "start": {"date": "2026-12-24"},
            "end": {"date": "2026-12-26"}
        })))
        .with_body(reply("new3"))
        .create();
    google(&server)
        .write("tok", &calendar(), &Write::Create { draft: day })
        .unwrap();
    mock.assert();
}

#[test]
fn updates_send_if_match_with_the_base_etag() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/calendars/c1/events/e1")
        .match_query(send_updates())
        .match_header("if-match", "\"etag-e1\"")
        .match_body(Matcher::PartialJson(json!({"summary": "New"})))
        .with_body(reply("e1"))
        .create();
    google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: single(),
                scope: ChangeScope::None,
                draft: draft("New"),
            },
        )
        .unwrap();
    mock.assert();
}

#[test]
fn update_of_this_occurrence_patches_the_instance() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/calendars/c1/events/m1_20261210T080000Z")
        .match_query(send_updates())
        .match_header("if-match", "\"etag-o10\"")
        .match_body(Matcher::PartialJson(json!({"summary": "Moved"})))
        .with_body(reply("m1_20261210T080000Z"))
        .create();
    google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: occurrence(),
                scope: ChangeScope::This,
                draft: draft("Moved"),
            },
        )
        .unwrap();
    mock.assert();
}

#[test]
fn update_of_the_series_patches_the_master() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/calendars/c1/events/m1")
        .match_query(send_updates())
        .match_header("if-match", "\"etag-m1\"")
        .match_body(Matcher::PartialJson(json!({
            "summary": "Renamed",
            "start": {"dateTime": "2026-11-26T12:00:00+02:00", "timeZone": "Europe/Kyiv"}
        })))
        .with_body(reply("m1"))
        .create();
    let mut renamed = draft("Renamed");
    renamed.start = at("2026-12-10T10:00:00Z");
    renamed.end = at("2026-12-10T11:00:00Z");
    google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: occurrence(),
                scope: ChangeScope::Series,
                draft: renamed,
            },
        )
        .unwrap();
    mock.assert();
}

#[test]
fn update_of_this_and_following_sets_until_then_inserts_a_new_series() {
    let mut server = mockito::Server::new();
    // The old series ends one second before the split occurrence; its count is dropped.
    let end_series = server
        .mock("PATCH", "/calendars/c1/events/m1")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({
            "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=TH;UNTIL=20261210T075959Z"]
        })))
        .with_body(reply("m1"))
        .create();
    let new_series = server
        .mock("POST", "/calendars/c1/events")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({
            "summary": "From now on",
            "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=TH"],
            "start": {"dateTime": "2026-12-10T10:00:00+02:00", "timeZone": "Europe/Kyiv"}
        })))
        .with_body(reply("m2"))
        .create();
    let mut change = draft("From now on");
    change.start = at("2026-12-10T08:00:00Z");
    change.end = at("2026-12-10T09:00:00Z");
    let remote = google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: occurrence(),
                scope: ChangeScope::Following,
                draft: change,
            },
        )
        .unwrap();
    end_series.assert();
    new_series.assert();
    assert_eq!(remote.unwrap().event.remote_id.as_deref(), Some("m2"));
}

#[test]
fn deletes_follow_the_scope() {
    let mut server = mockito::Server::new();
    let single_delete = server
        .mock("DELETE", "/calendars/c1/events/e1")
        .match_query(send_updates())
        .with_status(204)
        .create();
    let cancel_instance = server
        .mock("PATCH", "/calendars/c1/events/m1_20261210T080000Z")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({"status": "cancelled"})))
        .with_body(reply("m1_20261210T080000Z"))
        .create();
    let series_delete = server
        .mock("DELETE", "/calendars/c1/events/m1")
        .match_query(send_updates())
        .with_status(204)
        .create();
    let following = server
        .mock("PATCH", "/calendars/c1/events/m1")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({
            "recurrence": ["RRULE:FREQ=WEEKLY;BYDAY=TH;UNTIL=20261210T075959Z"]
        })))
        .with_body(reply("m1"))
        .create();
    let g = google(&server);
    let cases = [
        (single(), ChangeScope::None),
        (occurrence(), ChangeScope::This),
        (occurrence(), ChangeScope::Series),
        (occurrence(), ChangeScope::Following),
    ];
    for (target, scope) in cases {
        assert_eq!(
            g.write("tok", &calendar(), &Write::Delete { target, scope })
                .unwrap(),
            None
        );
    }
    single_delete.assert();
    cancel_instance.assert();
    series_delete.assert();
    following.assert();
}

#[test]
fn deleting_an_event_that_is_gone_succeeds() {
    let mut server = mockito::Server::new();
    let _gone = server
        .mock("DELETE", "/calendars/c1/events/e1")
        .match_query(Matcher::Any)
        .with_status(410)
        .with_body(r#"{"error":{"code":410,"message":"Resource has been deleted"}}"#)
        .create();
    let result = google(&server).write(
        "tok",
        &calendar(),
        &Write::Delete {
            target: single(),
            scope: ChangeScope::None,
        },
    );
    assert_eq!(result, Ok(None));
}

#[test]
fn a_changed_etag_maps_to_precondition_failed() {
    let mut server = mockito::Server::new();
    let _changed = server
        .mock("PATCH", "/calendars/c1/events/e1")
        .match_query(Matcher::Any)
        .with_status(412)
        .with_body(r#"{"error":{"code":412,"message":"Precondition Failed"}}"#)
        .create();
    let result = google(&server).write(
        "tok",
        &calendar(),
        &Write::Update {
            target: single(),
            scope: ChangeScope::None,
            draft: draft("x"),
        },
    );
    assert_eq!(result, Err(ProviderError::PreconditionFailed));
}

#[test]
fn new_attendees_are_sent_as_the_full_list_with_known_answers() {
    let mut server = mockito::Server::new();
    let mut target = single();
    target.attendees = vec![
        Attendee {
            email: "me@gmail.com".to_owned(),
            name: None,
            response: Response::Accepted,
            is_self: true,
            is_organizer: true,
        },
        Attendee {
            email: "ann@example.com".to_owned(),
            name: Some("Ann".to_owned()),
            response: Response::Accepted,
            is_self: false,
            is_organizer: false,
        },
    ];
    let mut change = draft("Meeting");
    change.attendees = vec!["ann@example.com".to_owned(), "bob@example.com".to_owned()];
    let mock = server
        .mock("PATCH", "/calendars/c1/events/e1")
        .match_query(send_updates())
        .match_body(Matcher::PartialJson(json!({
            "attendees": [
                {"email": "me@gmail.com", "responseStatus": "accepted"},
                {"email": "ann@example.com", "responseStatus": "accepted"},
                {"email": "bob@example.com"}
            ]
        })))
        .with_body(reply("e1"))
        .create();
    google(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target,
                scope: ChangeScope::None,
                draft: change,
            },
        )
        .unwrap();
    mock.assert();
}
