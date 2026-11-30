//! T031: Microsoft Graph client against mockito (contracts/providers.md, research R7).

use astro_core::model::{Calendar, EventKind, EventTime, Response};
use astro_daemon::http::Http;
use astro_daemon::provider::msgraph::MsGraph;
use astro_daemon::provider::{Provider, ProviderError, Window};
use jiff::Timestamp;
use jiff::civil::date;
use mockito::Matcher;

fn graph(server: &mockito::Server) -> MsGraph {
    MsGraph::with_base(Http::new(), &server.url())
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
        default_reminders: None,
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

#[test]
fn list_calendars_maps_name_color_and_write_access() {
    let mut server = mockito::Server::new();
    let page2 = format!("{}/me/calendars?page=2", server.url());
    let _p1 = server
        .mock("GET", "/me/calendars")
        .match_query(Matcher::Any)
        .match_header("authorization", "Bearer tok")
        .with_body(format!(
            r##"{{"value":[
                {{"id":"c1","name":"Calendar","color":"auto","hexColor":"#1A2B3C","canEdit":true}},
                {{"id":"c2","name":"Holidays","color":"lightGreen","hexColor":"","canEdit":false}}
            ],"@odata.nextLink":"{page2}"}}"##
        ))
        .create();
    let _p2 = server
        .mock("GET", "/me/calendars?page=2")
        .with_body(r#"{"value":[{"id":"c3","name":"Shared","color":"auto","canEdit":true}]}"#)
        .create();
    let calendars = graph(&server).list_calendars("tok").unwrap();
    assert_eq!(calendars.len(), 3);
    assert_eq!(calendars[0].remote_id, "c1");
    assert_eq!(calendars[0].provider_color, "#1a2b3c");
    assert!(calendars[0].writable);
    assert_eq!(calendars[1].name, "Holidays");
    assert!(!calendars[1].writable);
    assert!(calendars[1].provider_color.starts_with('#'));
    assert_ne!(calendars[1].provider_color, calendars[2].provider_color);
}

const DELTA_PAGE_1: &str = r#"{
  "value": [
    {
      "id": "e1", "type": "singleInstance", "subject": "Standup",
      "isAllDay": false,
      "start": {"dateTime": "2026-12-15T09:00:00.0000000", "timeZone": "UTC"},
      "end": {"dateTime": "2026-12-15T09:15:00.0000000", "timeZone": "UTC"},
      "originalStartTimeZone": "Europe/Kyiv",
      "location": {"displayName": "Room 1"},
      "body": {"contentType": "text", "content": "Notes"},
      "organizer": {"emailAddress": {"address": "boss@example.com", "name": "Boss"}},
      "responseStatus": {"response": "accepted"},
      "isReminderOn": true, "reminderMinutesBeforeStart": 15,
      "attendees": [
        {"emailAddress": {"address": "me@example.com", "name": "Me"}, "status": {"response": "accepted"}},
        {"emailAddress": {"address": "boss@example.com", "name": "Boss"}, "status": {"response": "none"}}
      ],
      "@odata.etag": "W/\"e1v1\""
    },
    {
      "id": "e2", "type": "occurrence", "seriesMasterId": "m1",
      "originalStart": "2026-12-16T10:00:00Z", "subject": "Weekly",
      "isAllDay": false,
      "start": {"dateTime": "2026-12-16T10:00:00.0000000", "timeZone": "UTC"},
      "end": {"dateTime": "2026-12-16T11:00:00.0000000", "timeZone": "UTC"},
      "originalStartTimeZone": "Pacific Standard Time",
      "responseStatus": {"response": "organizer"},
      "isReminderOn": false
    }
  ],
  "@odata.nextLink": "NEXT"
}"#;

const DELTA_PAGE_2: &str = r#"{
  "value": [
    {
      "id": "e3", "type": "singleInstance", "subject": "Holiday", "isAllDay": true,
      "start": {"dateTime": "2026-12-25T00:00:00.0000000", "timeZone": "UTC"},
      "end": {"dateTime": "2026-12-26T00:00:00.0000000", "timeZone": "UTC"},
      "responseStatus": {"response": "none"}
    },
    {
      "id": "far", "type": "singleInstance", "subject": "Far away", "isAllDay": false,
      "start": {"dateTime": "2027-08-01T09:00:00.0000000", "timeZone": "UTC"},
      "end": {"dateTime": "2027-08-01T10:00:00.0000000", "timeZone": "UTC"}
    },
    {"id": "gone", "@removed": {"reason": "deleted"}}
  ],
  "@odata.deltaLink": "DELTA"
}"#;

#[test]
fn initial_delta_follows_pages_and_maps_events() {
    let mut server = mockito::Server::new();
    let base = server.url();
    let _p1 = server
        .mock("GET", "/me/calendars/c1/calendarView/delta")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("startDateTime".into(), "2026-09-15T00:00:00Z".into()),
            Matcher::UrlEncoded("endDateTime".into(), "2027-03-15T00:00:00Z".into()),
        ]))
        .match_header("prefer", Matcher::Regex("odata.maxpagesize".into()))
        .with_body(DELTA_PAGE_1.replace("NEXT", &format!("{base}/next-page")))
        .create();
    let _p2 = server
        .mock("GET", "/next-page")
        .with_body(DELTA_PAGE_2.replace("DELTA", &format!("{base}/delta-link")))
        .create();

    let batch = graph(&server)
        .sync_events("tok", &calendar("c1"), window(), None)
        .unwrap();
    assert!(batch.full);
    assert_eq!(
        batch.cursor.as_deref(),
        Some(format!("{base}/delta-link").as_str())
    );
    assert_eq!(
        batch.upserts.len(),
        3,
        "far-away event is outside the window"
    );
    assert!(batch.deletes.contains(&"gone".to_owned()));
    assert!(batch.deletes.contains(&"far".to_owned()));

    let e1 = &batch.upserts[0];
    assert_eq!(e1.event.remote_id.as_deref(), Some("e1"));
    assert_eq!(e1.event.kind, EventKind::Single);
    assert_eq!(e1.event.title, "Standup");
    assert_eq!(
        e1.event.start,
        EventTime::At("2026-12-15T09:00:00Z".parse::<Timestamp>().unwrap())
    );
    assert_eq!(
        e1.event.end,
        EventTime::At("2026-12-15T09:15:00Z".parse::<Timestamp>().unwrap())
    );
    assert_eq!(e1.event.time_zone.as_deref(), Some("Europe/Kyiv"));
    assert_eq!(e1.event.location, "Room 1");
    assert_eq!(e1.event.description, "Notes");
    assert_eq!(
        e1.event.organizer_email.as_deref(),
        Some("boss@example.com")
    );
    assert_eq!(e1.event.my_response, Response::Accepted);
    assert_eq!(e1.event.reminder_minutes, Some(vec![15]));
    assert_eq!(e1.event.etag.as_deref(), Some("W/\"e1v1\""));
    assert_eq!(e1.attendees.len(), 2);
    assert!(
        e1.attendees
            .iter()
            .any(|a| a.email == "boss@example.com" && a.is_organizer)
    );

    let e2 = &batch.upserts[1];
    assert_eq!(e2.event.kind, EventKind::Occurrence);
    assert_eq!(e2.event.series_remote_id.as_deref(), Some("m1"));
    assert_eq!(
        e2.event.original_start,
        Some(EventTime::At(
            "2026-12-16T10:00:00Z".parse::<Timestamp>().unwrap()
        ))
    );
    assert_eq!(
        e2.event.time_zone, None,
        "Windows zone names are not stored"
    );
    assert_eq!(e2.event.my_response, Response::Organizer);
    assert_eq!(e2.event.reminder_minutes, Some(vec![]));

    let e3 = &batch.upserts[2];
    assert!(e3.event.all_day);
    assert_eq!(e3.event.start, EventTime::Date(date(2026, 12, 25)));
    assert_eq!(e3.event.end, EventTime::Date(date(2026, 12, 26)));
}

#[test]
fn incremental_sync_uses_the_stored_delta_link() {
    let mut server = mockito::Server::new();
    let cursor = format!("{}/delta-link?token=abc", server.url());
    let mock = server
        .mock("GET", "/delta-link?token=abc")
        .with_body(r#"{"value":[],"@odata.deltaLink":"NEW"}"#)
        .create();
    let batch = graph(&server)
        .sync_events("tok", &calendar("c1"), window(), Some(&cursor))
        .unwrap();
    mock.assert();
    assert!(!batch.full);
    assert_eq!(batch.cursor.as_deref(), Some("NEW"));
}

#[test]
fn expired_delta_maps_to_cursor_expired() {
    let mut server = mockito::Server::new();
    let cursor = format!("{}/delta-link", server.url());
    let _mock = server
        .mock("GET", "/delta-link")
        .with_status(410)
        .with_body(r#"{"error":{"code":"syncStateNotFound"}}"#)
        .create();
    let result = graph(&server).sync_events("tok", &calendar("c1"), window(), Some(&cursor));
    assert_eq!(result.unwrap_err(), ProviderError::CursorExpired);
}

#[test]
fn fetch_range_uses_calendar_view() {
    let mut server = mockito::Server::new();
    let mock = server
        .mock("GET", "/me/calendars/c1/calendarView")
        .match_query(Matcher::AllOf(vec![
            Matcher::UrlEncoded("startDateTime".into(), "2027-06-01T00:00:00Z".into()),
            Matcher::UrlEncoded("endDateTime".into(), "2027-07-01T00:00:00Z".into()),
        ]))
        .with_body(
            r#"{"value":[{"id":"x","type":"singleInstance","subject":"Later","isAllDay":false,
                "start":{"dateTime":"2027-06-10T09:00:00.0000000","timeZone":"UTC"},
                "end":{"dateTime":"2027-06-10T10:00:00.0000000","timeZone":"UTC"}}]}"#,
        )
        .create();
    let events = graph(&server)
        .fetch_range("tok", &calendar("c1"), date(2027, 6, 1), date(2027, 7, 1))
        .unwrap();
    mock.assert();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.title, "Later");
}

#[test]
fn get_event_returns_none_when_deleted() {
    let mut server = mockito::Server::new();
    let _mock = server
        .mock("GET", "/me/events/e9")
        .with_status(404)
        .create();
    assert_eq!(
        graph(&server)
            .get_event("tok", &calendar("c1"), "e9")
            .unwrap(),
        None
    );
}
