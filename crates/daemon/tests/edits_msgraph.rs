//! T057: Microsoft Graph writes against mockito (contracts/providers.md, research R10).

use astro_core::model::{
    Calendar, ChangeScope, Event, EventDraft, EventKind, EventSyncState, EventTime, Repeat,
    Response,
};
use astro_daemon::http::Http;
use astro_daemon::provider::msgraph::MsGraph;
use astro_daemon::provider::{Provider, ProviderError, Target, Write};
use jiff::Timestamp;
use mockito::Matcher;
use serde_json::json;

fn graph(server: &mockito::Server) -> MsGraph {
    MsGraph::with_base(Http::new(), &server.url())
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

fn event(remote_id: &str, kind: EventKind, start: &str, end: &str) -> Event {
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
        organizer_email: None,
        my_response: Response::Organizer,
        reminder_minutes: None,
        etag: Some("W/\"e1\"".to_owned()),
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
        ),
        master: None,
        attendees: Vec::new(),
        etag: Some("W/\"e1\"".to_owned()),
    }
}

const RECURRENCE: &str = r#"{"pattern":{"type":"weekly","interval":1,"daysOfWeek":["thursday"]},
    "range":{"type":"noEnd","startDate":"2026-11-26","recurrenceTimeZone":"Europe/Kyiv"}}"#;

/// The occurrence on Thursday 10 December of a weekly series that started on 26 November.
fn occurrence() -> Target {
    let mut master = event(
        "m1",
        EventKind::Master,
        "2026-11-26T08:00:00Z",
        "2026-11-26T09:00:00Z",
    );
    master.recurrence = Some(RECURRENCE.to_owned());
    let mut occurrence = event(
        "o10",
        EventKind::Occurrence,
        "2026-12-10T08:00:00Z",
        "2026-12-10T09:00:00Z",
    );
    occurrence.series_remote_id = Some("m1".to_owned());
    occurrence.original_start = Some(at("2026-12-10T08:00:00Z"));
    Target {
        event: occurrence,
        master: Some(master),
        attendees: Vec::new(),
        etag: Some("W/\"o10\"".to_owned()),
    }
}

fn created(id: &str) -> String {
    json!({
        "id": id, "type": "singleInstance", "subject": "Lunch", "isAllDay": false,
        "start": {"dateTime": "2026-12-03T09:00:00.0000000", "timeZone": "UTC"},
        "end": {"dateTime": "2026-12-03T10:00:00.0000000", "timeZone": "UTC"},
        "@odata.etag": "W/\"new\""
    })
    .to_string()
}

#[test]
fn create_posts_to_the_calendar_with_an_iana_time_zone() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("POST", "/me/calendars/c1/events")
        .match_header("authorization", "Bearer tok")
        .match_body(Matcher::PartialJson(json!({
            "subject": "Lunch",
            "isAllDay": false,
            "start": {"dateTime": "2026-12-03T11:00:00", "timeZone": "Europe/Kyiv"},
            "end": {"dateTime": "2026-12-03T12:00:00", "timeZone": "Europe/Kyiv"},
            "location": {"displayName": "Room 1"},
            "body": {"contentType": "text", "content": "Notes"}
        })))
        .with_status(201)
        .with_body(created("new1"))
        .create();
    let remote = graph(&server)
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
    assert_eq!(remote.event.etag.as_deref(), Some("W/\"new\""));
}

#[test]
fn a_recurring_create_sends_a_pattern_from_the_first_day() {
    let mut server = mockito::Server::new();
    let mut weekly = draft("Weekly");
    weekly.repeat = Some(Repeat::Weekly);
    let mock = server
        .mock("POST", "/me/calendars/c1/events")
        .match_body(Matcher::PartialJson(json!({
            "recurrence": {
                "pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["thursday"]},
                "range": {"type": "noEnd", "startDate": "2026-12-03"}
            }
        })))
        .with_status(201)
        .with_body(created("new2"))
        .create();
    graph(&server)
        .write("tok", &calendar(), &Write::Create { draft: weekly })
        .unwrap();
    mock.assert();

    let mut monthly = draft("Monthly");
    monthly.repeat = Some(Repeat::Monthly);
    let mock = server
        .mock("POST", "/me/calendars/c1/events")
        .match_body(Matcher::PartialJson(json!({
            "recurrence": {"pattern": {"type": "absoluteMonthly", "interval": 1, "dayOfMonth": 3}}
        })))
        .with_status(201)
        .with_body(created("new3"))
        .create();
    graph(&server)
        .write("tok", &calendar(), &Write::Create { draft: monthly })
        .unwrap();
    mock.assert();
}

#[test]
fn an_all_day_create_sends_midnights() {
    let mut server = mockito::Server::new();
    let mut day = draft("Holiday");
    day.all_day = true;
    day.start = EventTime::Date("2026-12-24".parse().unwrap());
    day.end = EventTime::Date("2026-12-26".parse().unwrap());
    day.time_zone = None;
    let mock = server
        .mock("POST", "/me/calendars/c1/events")
        .match_body(Matcher::PartialJson(json!({
            "isAllDay": true,
            "start": {"dateTime": "2026-12-24T00:00:00"},
            "end": {"dateTime": "2026-12-26T00:00:00"}
        })))
        .with_status(201)
        .with_body(created("new4"))
        .create();
    graph(&server)
        .write("tok", &calendar(), &Write::Create { draft: day })
        .unwrap();
    mock.assert();
}

#[test]
fn update_of_a_single_event_patches_it() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/me/events/e1")
        .match_body(Matcher::PartialJson(json!({
            "subject": "New",
            "start": {"dateTime": "2026-12-03T11:00:00", "timeZone": "Europe/Kyiv"}
        })))
        .with_body(created("e1"))
        .create();
    let remote = graph(&server)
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
    assert_eq!(remote.unwrap().event.remote_id.as_deref(), Some("e1"));
}

#[test]
fn update_of_this_occurrence_patches_the_occurrence() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("PATCH", "/me/events/o10")
        .match_body(Matcher::PartialJson(json!({"subject": "Moved"})))
        .with_body(created("o10"))
        .create();
    let mut moved = draft("Moved");
    moved.start = at("2026-12-10T10:00:00Z");
    moved.end = at("2026-12-10T11:00:00Z");
    graph(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: occurrence(),
                scope: ChangeScope::This,
                draft: moved,
            },
        )
        .unwrap();
    mock.assert();
}

#[test]
fn update_of_the_series_patches_the_master_with_the_same_shift() {
    let mut server = mockito::Server::new();
    // The occurrence moves from 10:00 to 12:00 Kyiv time; the master moves by the same two
    // hours on its own first day.
    let mock = server
        .mock("PATCH", "/me/events/m1")
        .match_body(Matcher::PartialJson(json!({
            "subject": "Renamed",
            "start": {"dateTime": "2026-11-26T12:00:00", "timeZone": "Europe/Kyiv"},
            "end": {"dateTime": "2026-11-26T13:00:00", "timeZone": "Europe/Kyiv"}
        })))
        .with_body(created("m1"))
        .create();
    let mut renamed = draft("Renamed");
    renamed.start = at("2026-12-10T10:00:00Z");
    renamed.end = at("2026-12-10T11:00:00Z");
    graph(&server)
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
fn update_of_this_and_following_ends_the_series_then_creates_a_new_one() {
    let mut server = mockito::Server::new();
    let end_series = server
        .mock("PATCH", "/me/events/m1")
        .match_body(Matcher::PartialJson(json!({
            "recurrence": {
                "pattern": {"type": "weekly", "daysOfWeek": ["thursday"]},
                "range": {"type": "endDate", "startDate": "2026-11-26", "endDate": "2026-12-09"}
            }
        })))
        .with_body(created("m1"))
        .create();
    let new_series = server
        .mock("POST", "/me/calendars/c1/events")
        .match_body(Matcher::PartialJson(json!({
            "subject": "From now on",
            "start": {"dateTime": "2026-12-10T10:00:00", "timeZone": "Europe/Kyiv"},
            "recurrence": {
                "pattern": {"type": "weekly", "daysOfWeek": ["thursday"]},
                "range": {"type": "noEnd", "startDate": "2026-12-10"}
            }
        })))
        .with_status(201)
        .with_body(created("m2"))
        .create();
    let mut change = draft("From now on");
    change.start = at("2026-12-10T08:00:00Z");
    change.end = at("2026-12-10T09:00:00Z");
    let remote = graph(&server)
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
        .mock("DELETE", "/me/events/e1")
        .with_status(204)
        .create();
    let this_delete = server
        .mock("DELETE", "/me/events/o10")
        .with_status(204)
        .create();
    let series_delete = server
        .mock("DELETE", "/me/events/m1")
        .with_status(204)
        .create();
    let following = server
        .mock("PATCH", "/me/events/m1")
        .match_body(Matcher::PartialJson(json!({
            "recurrence": {"range": {"type": "endDate", "endDate": "2026-12-09"}}
        })))
        .with_body(created("m1"))
        .create();
    let g = graph(&server);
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
    this_delete.assert();
    series_delete.assert();
    following.assert();
}

#[test]
fn deleting_an_event_that_is_gone_succeeds() {
    let mut server = mockito::Server::new();
    let _gone = server
        .mock("DELETE", "/me/events/e1")
        .with_status(404)
        .with_body(r#"{"error":{"code":"ErrorItemNotFound","message":"gone"}}"#)
        .create();
    let result = graph(&server).write(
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
fn a_read_only_calendar_maps_to_forbidden() {
    let mut server = mockito::Server::new();
    let _denied = server
        .mock("PATCH", "/me/events/e1")
        .with_status(403)
        .with_body(r#"{"error":{"code":"ErrorAccessDenied","message":"Access is denied."}}"#)
        .create();
    let result = graph(&server).write(
        "tok",
        &calendar(),
        &Write::Update {
            target: single(),
            scope: ChangeScope::None,
            draft: draft("x"),
        },
    );
    assert!(matches!(result, Err(ProviderError::Forbidden(_))));
}

#[test]
fn new_attendees_are_sent_as_the_full_list() {
    let mut server = mockito::Server::new();
    let mut with_guest = draft("Meeting");
    with_guest.attendees = vec!["ann@example.com".to_owned(), "bob@example.com".to_owned()];
    let mock = server
        .mock("POST", "/me/calendars/c1/events")
        .match_body(Matcher::PartialJson(json!({
            "attendees": [
                {"emailAddress": {"address": "ann@example.com"}, "type": "required"},
                {"emailAddress": {"address": "bob@example.com"}, "type": "required"}
            ]
        })))
        .with_status(201)
        .with_body(created("new5"))
        .create();
    graph(&server)
        .write("tok", &calendar(), &Write::Create { draft: with_guest })
        .unwrap();
    mock.assert();

    // An update that does not change the attendees leaves them out.
    let unchanged = server
        .mock("PATCH", "/me/events/e1")
        .match_request(|request| !request.utf8_lossy_body().unwrap().contains("attendees"))
        .with_body(created("e1"))
        .create();
    graph(&server)
        .write(
            "tok",
            &calendar(),
            &Write::Update {
                target: single(),
                scope: ChangeScope::None,
                draft: draft("Same people"),
            },
        )
        .unwrap();
    unchanged.assert();
}
