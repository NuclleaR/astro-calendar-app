//! T046: Google Calendar client against mockito (contracts/providers.md, research R8).

use astro_core::model::{Calendar, EventKind, EventTime, Response};
use astro_daemon::http::Http;
use astro_daemon::provider::google::GoogleCalendar;
use astro_daemon::provider::{Provider, ProviderError, RemoteEvent, Window};
use jiff::Timestamp;
use jiff::civil::date;
use mockito::Matcher;

fn google(server: &mockito::Server) -> GoogleCalendar {
    GoogleCalendar::with_base(Http::new(), &server.url())
}

fn calendar(remote_id: &str) -> Calendar {
    Calendar {
        id: 1,
        account_id: 1,
        remote_id: remote_id.to_owned(),
        name: "Calendar".to_owned(),
        provider_color: "#000000".to_owned(),
        color_override: None,
        visible: true,
        writable: true,
        default_reminders: Some(vec![10]),
        sync_cursor: None,
        window_start: None,
        window_end: None,
    }
}

fn window() -> Window {
    Window {
        start: date(2026, 9, 15),
        end: date(2027, 3, 15),
    }
}

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn find<'a>(events: &'a [RemoteEvent], id: &str) -> &'a RemoteEvent {
    events
        .iter()
        .find(|e| e.event.remote_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no event {id}"))
}

fn initial_query() -> Matcher {
    Matcher::AllOf(vec![
        Matcher::UrlEncoded("singleEvents".into(), "false".into()),
        Matcher::UrlEncoded("showDeleted".into(), "true".into()),
        Matcher::UrlEncoded("timeMin".into(), "2026-09-15T00:00:00Z".into()),
    ])
}

// ------------------------------------------------------------- calendars

#[test]
fn list_calendars_maps_color_access_and_default_reminders() {
    let mut server = mockito::Server::new();
    let _p1 = server
        .mock("GET", "/users/me/calendarList")
        .match_query(Matcher::Missing)
        .match_header("authorization", "Bearer tok")
        .with_body(
            r##"{"items":[
                {"id":"me@gmail.com","summary":"Me","backgroundColor":"#9FC6E7","accessRole":"owner",
                 "defaultReminders":[{"method":"popup","minutes":10},{"method":"email","minutes":30}]},
                {"id":"holidays","summary":"Holidays","backgroundColor":"#16a765","accessRole":"reader"}
            ],"nextPageToken":"p2"}"##,
        )
        .create();
    let _p2 = server
        .mock("GET", "/users/me/calendarList")
        .match_query(Matcher::UrlEncoded("pageToken".into(), "p2".into()))
        .with_body(
            r##"{"items":[
                {"id":"team","summary":"Team","summaryOverride":"My team","backgroundColor":"#ff887c","accessRole":"writer"},
                {"id":"gone","summary":"Gone","backgroundColor":"#000000","accessRole":"owner","deleted":true}
            ]}"##,
        )
        .create();
    let calendars = google(&server).list_calendars("tok").unwrap();
    assert_eq!(calendars.len(), 3, "deleted entries are skipped");
    let me = &calendars[0];
    assert_eq!(me.remote_id, "me@gmail.com");
    assert_eq!(me.name, "Me");
    assert_eq!(me.provider_color, "#9fc6e7");
    assert!(me.writable);
    assert_eq!(
        me.default_reminders,
        Some(vec![10]),
        "email reminders are ignored"
    );
    assert!(!calendars[1].writable, "reader is read-only");
    assert_eq!(calendars[1].default_reminders, None);
    assert_eq!(calendars[2].name, "My team");
    assert!(calendars[2].writable, "writer can edit");
}

// ---------------------------------------------------------- initial sync

#[test]
fn initial_sync_lists_from_the_window_start_and_stores_the_sync_token() {
    let mut server = mockito::Server::new();
    let _p1 = server
        .mock("GET", "/calendars/me%40gmail.com/events")
        .match_query(initial_query())
        .with_body(
            r#"{"items":[
                {"id":"e1","status":"confirmed","summary":"One","etag":"\"1\"",
                 "start":{"dateTime":"2026-12-15T09:00:00Z"},"end":{"dateTime":"2026-12-15T10:00:00Z"}}
            ],"nextPageToken":"p2"}"#,
        )
        .create();
    let _p2 = server
        .mock("GET", "/calendars/me%40gmail.com/events")
        .match_query(Matcher::AllOf(vec![
            initial_query(),
            Matcher::UrlEncoded("pageToken".into(), "p2".into()),
        ]))
        .with_body(
            r#"{"items":[
                {"id":"e2","status":"confirmed","summary":"Two",
                 "start":{"dateTime":"2026-12-16T09:00:00Z"},"end":{"dateTime":"2026-12-16T10:00:00Z"}},
                {"id":"far","status":"confirmed","summary":"Far",
                 "start":{"dateTime":"2028-01-01T09:00:00Z"},"end":{"dateTime":"2028-01-01T10:00:00Z"}}
            ],"nextSyncToken":"sync-1"}"#,
        )
        .create();
    let batch = google(&server)
        .sync_events("tok", &calendar("me@gmail.com"), window(), None)
        .unwrap();
    assert!(batch.full);
    assert_eq!(batch.cursor.as_deref(), Some("sync-1"));
    let ids: Vec<_> = batch
        .upserts
        .iter()
        .filter_map(|e| e.event.remote_id.as_deref())
        .collect();
    assert_eq!(ids, ["e1", "e2"], "events after the window are not stored");
}

// ------------------------------------------------------ incremental sync

#[test]
fn later_syncs_send_only_the_sync_token() {
    let mut server = mockito::Server::new();
    let _m = server
        .mock("GET", "/calendars/cal/events")
        .match_query(Matcher::Exact(
            "singleEvents=false&showDeleted=true&syncToken=sync-1".into(),
        ))
        .with_body(
            r#"{"items":[
                {"id":"e1","status":"confirmed","summary":"Changed",
                 "start":{"dateTime":"2026-12-15T11:00:00Z"},"end":{"dateTime":"2026-12-15T12:00:00Z"}},
                {"id":"e2","status":"cancelled"},
                {"id":"m1_20261208T090000Z","status":"cancelled","recurringEventId":"m1",
                 "originalStartTime":{"dateTime":"2026-12-08T09:00:00Z"}},
                {"id":"moved","status":"confirmed","summary":"Moved away",
                 "start":{"dateTime":"2028-01-01T09:00:00Z"},"end":{"dateTime":"2028-01-01T10:00:00Z"}}
            ],"nextSyncToken":"sync-2"}"#,
        )
        .create();
    let batch = google(&server)
        .sync_events("tok", &calendar("cal"), window(), Some("sync-1"))
        .unwrap();
    assert!(!batch.full);
    assert_eq!(batch.cursor.as_deref(), Some("sync-2"));
    assert_eq!(batch.upserts.len(), 1);
    assert_eq!(batch.upserts[0].event.title, "Changed");
    for id in ["e2", "m1_20261208T090000Z", "moved"] {
        assert!(batch.deletes.contains(&id.to_owned()), "{id} is deleted");
    }
    assert!(
        batch.series_refreshed.contains(&"e2".to_owned()),
        "a cancelled event may be a series master: its occurrences go too"
    );
}

#[test]
fn an_expired_sync_token_maps_to_cursor_expired() {
    let mut server = mockito::Server::new();
    let _m = server
        .mock("GET", "/calendars/cal/events")
        .match_query(Matcher::Any)
        .with_status(410)
        .with_body(r#"{"error":{"code":410,"message":"Sync token is no longer valid"}}"#)
        .create();
    let result = google(&server).sync_events("tok", &calendar("cal"), window(), Some("old"));
    assert_eq!(result, Err(ProviderError::CursorExpired));
}

// ------------------------------------------------------ recurring events

#[test]
fn recurring_masters_are_expanded_with_instances_in_the_window() {
    let mut server = mockito::Server::new();
    let _list = server
        .mock("GET", "/calendars/cal/events")
        .match_query(initial_query())
        .with_body(
            r#"{"items":[
                {"id":"m1","status":"confirmed","summary":"Weekly","recurrence":["RRULE:FREQ=WEEKLY"],
                 "start":{"dateTime":"2026-12-01T09:00:00Z"},"end":{"dateTime":"2026-12-01T09:30:00Z"}},
                {"id":"m1_20261208T090000Z","status":"confirmed","summary":"Weekly (moved)",
                 "recurringEventId":"m1","originalStartTime":{"dateTime":"2026-12-08T09:00:00Z"},
                 "start":{"dateTime":"2026-12-08T11:00:00Z"},"end":{"dateTime":"2026-12-08T11:30:00Z"}}
            ],"nextSyncToken":"s"}"#,
        )
        .create();
    let _instances = server
        .mock("GET", "/calendars/cal/events/m1/instances")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("timeMin".into(), "2026-09-15T00:00:00Z".into()),
            Matcher::UrlEncoded("timeMax".into(), "2027-03-15T00:00:00Z".into()),
        ]))
        .with_body(
            r#"{"items":[
                {"id":"m1_20261201T090000Z","status":"confirmed","summary":"Weekly","recurringEventId":"m1",
                 "originalStartTime":{"dateTime":"2026-12-01T09:00:00Z"},
                 "start":{"dateTime":"2026-12-01T09:00:00Z"},"end":{"dateTime":"2026-12-01T09:30:00Z"}},
                {"id":"m1_20261208T090000Z","status":"confirmed","summary":"Weekly (moved)",
                 "recurringEventId":"m1","originalStartTime":{"dateTime":"2026-12-08T09:00:00Z"},
                 "start":{"dateTime":"2026-12-08T11:00:00Z"},"end":{"dateTime":"2026-12-08T11:30:00Z"}},
                {"id":"m1_20261215T090000Z","status":"confirmed","summary":"Weekly","recurringEventId":"m1",
                 "originalStartTime":{"dateTime":"2026-12-15T09:00:00Z"},
                 "start":{"dateTime":"2026-12-15T09:00:00Z"},"end":{"dateTime":"2026-12-15T09:30:00Z"}}
            ]}"#,
        )
        .expect(1)
        .create();
    let batch = google(&server)
        .sync_events("tok", &calendar("cal"), window(), None)
        .unwrap();

    let master = find(&batch.upserts, "m1");
    assert_eq!(master.event.kind, EventKind::Master);
    assert!(
        master
            .event
            .recurrence
            .as_deref()
            .unwrap()
            .contains("FREQ=WEEKLY")
    );

    let plain = find(&batch.upserts, "m1_20261201T090000Z");
    assert_eq!(plain.event.kind, EventKind::Occurrence);
    assert_eq!(plain.event.series_remote_id.as_deref(), Some("m1"));
    assert_eq!(plain.event.original_start, Some(at("2026-12-01T09:00:00Z")));

    let moved = find(&batch.upserts, "m1_20261208T090000Z");
    assert_eq!(moved.event.kind, EventKind::Exception);
    assert_eq!(moved.event.start, at("2026-12-08T11:00:00Z"));
    assert_eq!(
        batch
            .upserts
            .iter()
            .filter(|e| e.event.remote_id.as_deref() == Some("m1_20261208T090000Z"))
            .count(),
        1,
        "an exception is listed once"
    );
    assert_eq!(batch.series_refreshed, vec!["m1".to_owned()]);
}

#[test]
fn an_instance_with_its_own_title_is_an_exception() {
    let mut server = mockito::Server::new();
    let _list = server
        .mock("GET", "/calendars/cal/events")
        .match_query(Matcher::Exact(
            "singleEvents=false&showDeleted=true&syncToken=s1".into(),
        ))
        .with_body(
            r#"{"items":[
                {"id":"m1","status":"confirmed","summary":"Weekly","recurrence":["RRULE:FREQ=WEEKLY"],
                 "start":{"dateTime":"2026-12-01T09:00:00Z"},"end":{"dateTime":"2026-12-01T09:30:00Z"}}
            ],"nextSyncToken":"s2"}"#,
        )
        .create();
    // Only the master changed; its renamed occurrence comes back through instances only.
    let _instances = server
        .mock("GET", "/calendars/cal/events/m1/instances")
        .match_query(Matcher::Any)
        .with_body(
            r#"{"items":[
                {"id":"m1_20261208T090000Z","status":"confirmed","summary":"Special",
                 "recurringEventId":"m1","originalStartTime":{"dateTime":"2026-12-08T09:00:00Z"},
                 "start":{"dateTime":"2026-12-08T09:00:00Z"},"end":{"dateTime":"2026-12-08T09:30:00Z"}}
            ]}"#,
        )
        .create();
    let batch = google(&server)
        .sync_events("tok", &calendar("cal"), window(), Some("s1"))
        .unwrap();
    assert_eq!(
        find(&batch.upserts, "m1_20261208T090000Z").event.kind,
        EventKind::Exception
    );
}

// --------------------------------------------------------- field mapping

#[test]
fn fields_map_per_the_contract() {
    let mut server = mockito::Server::new();
    let _list = server
        .mock("GET", "/calendars/cal/events")
        .match_query(initial_query())
        .with_body(
            r#"{"items":[
                {"id":"t","status":"confirmed","summary":"Meeting","etag":"\"etag-1\"",
                 "location":"Room 1","description":"Notes",
                 "start":{"dateTime":"2026-12-15T09:00:00+02:00","timeZone":"Europe/Kyiv"},
                 "end":{"dateTime":"2026-12-15T10:00:00+02:00","timeZone":"Europe/Kyiv"},
                 "organizer":{"email":"boss@example.com"},
                 "attendees":[
                   {"email":"boss@example.com","displayName":"Boss","organizer":true,"responseStatus":"accepted"},
                   {"email":"me@gmail.com","self":true,"responseStatus":"tentative"},
                   {"email":"other@example.com","responseStatus":"needsAction"}
                 ],
                 "reminders":{"useDefault":true}},
                {"id":"d","status":"confirmed","summary":"Holiday",
                 "start":{"date":"2026-12-24"},"end":{"date":"2026-12-25"},
                 "organizer":{"email":"me@gmail.com","self":true},
                 "reminders":{"useDefault":false,"overrides":[{"method":"email","minutes":60},{"method":"popup","minutes":5}]}},
                {"id":"n","status":"confirmed","summary":"",
                 "start":{"dateTime":"2026-12-16T09:00:00Z"},"end":{"dateTime":"2026-12-16T09:00:00Z"},
                 "reminders":{"useDefault":false}}
            ],"nextSyncToken":"s"}"#,
        )
        .create();
    let batch = google(&server)
        .sync_events("tok", &calendar("cal"), window(), None)
        .unwrap();

    let timed = find(&batch.upserts, "t");
    assert_eq!(timed.event.kind, EventKind::Single);
    assert_eq!(timed.event.title, "Meeting");
    assert!(!timed.event.all_day);
    assert_eq!(timed.event.start, at("2026-12-15T07:00:00Z"));
    assert_eq!(timed.event.end, at("2026-12-15T08:00:00Z"));
    assert_eq!(timed.event.time_zone.as_deref(), Some("Europe/Kyiv"));
    assert_eq!(timed.event.location, "Room 1");
    assert_eq!(timed.event.description, "Notes");
    assert_eq!(
        timed.event.organizer_email.as_deref(),
        Some("boss@example.com")
    );
    assert_eq!(timed.event.my_response, Response::Tentative);
    assert_eq!(
        timed.event.reminder_minutes,
        Some(vec![10]),
        "calendar default"
    );
    assert_eq!(timed.event.etag.as_deref(), Some("\"etag-1\""));
    assert_eq!(timed.attendees.len(), 3);
    let boss = &timed.attendees[0];
    assert!(boss.is_organizer && !boss.is_self);
    assert_eq!(boss.name.as_deref(), Some("Boss"));
    assert_eq!(boss.response, Response::Accepted);
    assert!(timed.attendees[1].is_self);
    assert_eq!(timed.attendees[2].response, Response::NeedsAction);

    let day = find(&batch.upserts, "d");
    assert!(day.event.all_day);
    assert_eq!(day.event.start, EventTime::Date(date(2026, 12, 24)));
    assert_eq!(day.event.end, EventTime::Date(date(2026, 12, 25)));
    assert_eq!(day.event.my_response, Response::Organizer);
    assert_eq!(day.event.reminder_minutes, Some(vec![5]), "popup only");

    let none = find(&batch.upserts, "n");
    assert_eq!(none.event.reminder_minutes, Some(Vec::new()));
}

// --------------------------------------------------- range and single get

#[test]
fn fetch_range_expands_recurring_events_on_the_server() {
    let mut server = mockito::Server::new();
    let _m = server
        .mock("GET", "/calendars/cal/events")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("singleEvents".into(), "true".into()),
            Matcher::UrlEncoded("timeMin".into(), "2027-06-01T00:00:00Z".into()),
            Matcher::UrlEncoded("timeMax".into(), "2027-07-01T00:00:00Z".into()),
        ]))
        .with_body(
            r#"{"items":[
                {"id":"m1_20270610T090000Z","status":"confirmed","summary":"Weekly","recurringEventId":"m1",
                 "originalStartTime":{"dateTime":"2027-06-10T09:00:00Z"},
                 "start":{"dateTime":"2027-06-10T09:00:00Z"},"end":{"dateTime":"2027-06-10T09:30:00Z"}},
                {"id":"x","status":"cancelled"}
            ]}"#,
        )
        .create();
    let events = google(&server)
        .fetch_range("tok", &calendar("cal"), date(2027, 6, 1), date(2027, 7, 1))
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.kind, EventKind::Occurrence);
    assert_eq!(events[0].event.series_remote_id.as_deref(), Some("m1"));
}

#[test]
fn get_event_returns_none_for_deleted_events() {
    let mut server = mockito::Server::new();
    let _ok = server
        .mock("GET", "/calendars/cal/events/e1")
        .with_body(
            r#"{"id":"e1","status":"confirmed","summary":"One",
                "start":{"dateTime":"2026-12-15T09:00:00Z"},"end":{"dateTime":"2026-12-15T10:00:00Z"}}"#,
        )
        .create();
    let _cancelled = server
        .mock("GET", "/calendars/cal/events/e2")
        .with_body(r#"{"id":"e2","status":"cancelled"}"#)
        .create();
    let _missing = server
        .mock("GET", "/calendars/cal/events/e3")
        .with_status(404)
        .with_body(r#"{"error":{"code":404,"message":"Not Found"}}"#)
        .create();
    let _gone = server
        .mock("GET", "/calendars/cal/events/e4")
        .with_status(410)
        .with_body(r#"{"error":{"code":410,"message":"Resource has been deleted"}}"#)
        .create();
    let g = google(&server);
    let cal = calendar("cal");
    assert_eq!(
        g.get_event("tok", &cal, "e1").unwrap().unwrap().event.title,
        "One"
    );
    assert_eq!(g.get_event("tok", &cal, "e2").unwrap(), None);
    assert_eq!(g.get_event("tok", &cal, "e3").unwrap(), None);
    assert_eq!(g.get_event("tok", &cal, "e4").unwrap(), None);
}
