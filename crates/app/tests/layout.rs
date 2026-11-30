//! T033: pure view layout (FR-010, FR-011, FR-013, FR-039, FR-041).

use astro_calendar::layout::{
    Bar, Period, TimedBlock, agenda_days, month_weeks, period, step, time_grid,
};
use astro_core::model::{
    AccountKind, Event, EventKind, EventSyncState, EventTime, NewAccount, NewCalendar, NewEvent,
    Provider, Response, ViewKind,
};
use astro_core::store::Store;
use jiff::Timestamp;
use jiff::civil::{Date, Weekday, date};
use jiff::tz::TimeZone;

fn base(id: i64, start: EventTime, end: EventTime, all_day: bool) -> Event {
    Event {
        id,
        calendar_id: 1,
        remote_id: Some(format!("r{id}")),
        kind: EventKind::Single,
        series_remote_id: None,
        original_start: None,
        title: format!("e{id}"),
        all_day,
        start,
        end,
        time_zone: None,
        location: String::new(),
        description: String::new(),
        recurrence: None,
        organizer_email: None,
        my_response: Response::None,
        reminder_minutes: None,
        etag: None,
        sync_state: EventSyncState::Synced,
    }
}

fn timed(id: i64, start: &str, end: &str) -> Event {
    base(
        id,
        EventTime::At(start.parse::<Timestamp>().unwrap()),
        EventTime::At(end.parse::<Timestamp>().unwrap()),
        false,
    )
}

fn all_day(id: i64, start: Date, end: Date) -> Event {
    base(id, EventTime::Date(start), EventTime::Date(end), true)
}

fn kyiv() -> TimeZone {
    TimeZone::get("Europe/Kyiv").unwrap()
}

fn block(blocks: &[TimedBlock], event: usize) -> &TimedBlock {
    blocks
        .iter()
        .find(|b| b.event == event)
        .expect("block for event")
}

fn bar(bars: &[Bar], event: usize) -> &Bar {
    bars.iter()
        .find(|b| b.event == event)
        .expect("bar for event")
}

// ---------------------------------------------------------------- periods

#[test]
fn periods_follow_the_view_and_the_first_day_of_the_week() {
    let thursday = date(2026, 12, 3);
    assert_eq!(
        period(ViewKind::Day, thursday, Weekday::Monday),
        Period {
            start: thursday,
            end: date(2026, 12, 4)
        }
    );
    assert_eq!(
        period(ViewKind::Week, thursday, Weekday::Monday),
        Period {
            start: date(2026, 11, 30),
            end: date(2026, 12, 7)
        }
    );
    assert_eq!(
        period(ViewKind::Week, thursday, Weekday::Sunday),
        Period {
            start: date(2026, 11, 29),
            end: date(2026, 12, 6)
        }
    );
    // The month grid covers whole weeks around December 2026 (1 Dec is a Tuesday).
    assert_eq!(
        period(ViewKind::Month, date(2026, 12, 15), Weekday::Monday),
        Period {
            start: date(2026, 11, 30),
            end: date(2027, 1, 4)
        }
    );
    assert_eq!(
        period(ViewKind::Month, date(2026, 12, 15), Weekday::Sunday),
        Period {
            start: date(2026, 11, 29),
            end: date(2027, 1, 3)
        }
    );
}

#[test]
fn previous_and_next_move_by_the_view_period() {
    let d = date(2026, 12, 3);
    assert_eq!(step(ViewKind::Day, d, true), date(2026, 12, 4));
    assert_eq!(step(ViewKind::Day, d, false), date(2026, 12, 2));
    assert_eq!(step(ViewKind::Week, d, true), date(2026, 12, 10));
    assert_eq!(step(ViewKind::Week, d, false), date(2026, 11, 26));
    assert_eq!(
        step(ViewKind::Month, date(2027, 1, 31), true),
        date(2027, 2, 28)
    );
    assert_eq!(step(ViewKind::Month, d, false), date(2026, 11, 3));
    // FR-039: the agenda moves by a month.
    assert_eq!(step(ViewKind::Agenda, d, true), date(2027, 1, 3));
    assert_eq!(step(ViewKind::Agenda, d, false), date(2026, 11, 3));
}

// ------------------------------------------------------------- time grid

#[test]
fn overlapping_timed_events_get_side_by_side_columns() {
    let events = [
        timed(1, "2026-12-01T09:00:00Z", "2026-12-01T11:00:00Z"),
        timed(2, "2026-12-01T09:30:00Z", "2026-12-01T10:00:00Z"),
        timed(3, "2026-12-01T10:00:00Z", "2026-12-01T10:30:00Z"),
        timed(4, "2026-12-01T12:00:00Z", "2026-12-01T13:00:00Z"),
    ];
    let week = period(ViewKind::Week, date(2026, 12, 1), Weekday::Monday);
    let grid = time_grid(&events, week, &TimeZone::UTC, 15);

    let a = block(&grid.blocks, 0);
    assert_eq!((a.day, a.start_minute, a.end_minute), (1, 540, 660));
    assert_eq!((a.column, a.columns), (0, 2));
    let b = block(&grid.blocks, 1);
    assert_eq!((b.column, b.columns), (1, 2));
    // Event 3 starts when event 2 ends, so it reuses column 1 next to event 1.
    let c = block(&grid.blocks, 2);
    assert_eq!((c.column, c.columns), (1, 2));
    let d = block(&grid.blocks, 3);
    assert_eq!((d.column, d.columns), (0, 1));
    assert!(grid.all_day.is_empty());
}

#[test]
fn short_events_overlap_by_their_drawn_height() {
    let events = [
        timed(1, "2026-12-01T09:00:00Z", "2026-12-01T09:00:00Z"),
        timed(2, "2026-12-01T09:10:00Z", "2026-12-01T10:00:00Z"),
    ];
    let day = period(ViewKind::Day, date(2026, 12, 1), Weekday::Monday);
    let grid = time_grid(&events, day, &TimeZone::UTC, 15);
    assert_eq!(block(&grid.blocks, 0).columns, 2);
    assert_eq!(block(&grid.blocks, 1).column, 1);
}

#[test]
fn all_day_and_multi_day_events_go_to_the_all_day_row() {
    let events = [
        all_day(1, date(2026, 12, 1), date(2026, 12, 3)),
        timed(2, "2026-12-02T20:00:00Z", "2026-12-04T08:00:00Z"),
        timed(3, "2026-12-01T09:00:00Z", "2026-12-01T10:00:00Z"),
        // Ends at midnight: still one day.
        timed(4, "2026-12-01T22:00:00Z", "2026-12-02T00:00:00Z"),
        // Starts before the week: clipped to its first day.
        all_day(5, date(2026, 11, 25), date(2026, 12, 2)),
    ];
    let week = period(ViewKind::Week, date(2026, 12, 1), Weekday::Monday);
    let grid = time_grid(&events, week, &TimeZone::UTC, 15);

    assert_eq!(grid.blocks.len(), 2);
    assert_eq!(block(&grid.blocks, 3).end_minute, 1440);

    let first = bar(&grid.all_day, 0);
    assert_eq!((first.first, first.span), (1, 2));
    let multi = bar(&grid.all_day, 1);
    assert_eq!((multi.first, multi.span), (2, 3));
    assert_ne!(
        first.lane, multi.lane,
        "overlapping bars use different lanes"
    );
    let clipped = bar(&grid.all_day, 4);
    assert_eq!((clipped.first, clipped.span), (0, 2));
}

#[test]
fn utc_instants_convert_to_the_local_time_zone() {
    // 22:30 UTC on 1 December is 00:30 on 2 December in Kyiv (UTC+2).
    let events = [timed(1, "2026-12-01T22:30:00Z", "2026-12-01T23:00:00Z")];
    let week = period(ViewKind::Week, date(2026, 12, 1), Weekday::Monday);
    let grid = time_grid(&events, week, &kyiv(), 15);
    let b = block(&grid.blocks, 0);
    assert_eq!((b.day, b.start_minute, b.end_minute), (2, 30, 60));
}

// ---------------------------------------------------------------- month

#[test]
fn month_rows_span_multi_day_events_across_cells() {
    let events = [
        // Saturday 5 to Tuesday 8 December (end exclusive), across two week rows.
        all_day(1, date(2026, 12, 5), date(2026, 12, 9)),
        timed(2, "2026-12-07T09:00:00Z", "2026-12-07T10:00:00Z"),
    ];
    let month = period(ViewKind::Month, date(2026, 12, 1), Weekday::Monday);
    let weeks = month_weeks(&events, month, &TimeZone::UTC);
    assert_eq!(weeks.len(), 5);

    let tail = bar(&weeks[0], 0);
    assert_eq!((tail.first, tail.span), (5, 2));
    let head = bar(&weeks[1], 0);
    assert_eq!((head.first, head.span, head.lane), (0, 2, 0));
    let single = bar(&weeks[1], 1);
    assert_eq!((single.first, single.span, single.lane), (0, 1, 1));
    assert!(weeks[2].is_empty());
}

// --------------------------------------------------------------- agenda

#[test]
fn agenda_groups_by_local_date_and_lists_only_days_with_events() {
    let events = [
        timed(1, "2026-12-01T22:30:00Z", "2026-12-01T23:00:00Z"),
        all_day(2, date(2026, 12, 2), date(2026, 12, 4)),
        timed(3, "2026-12-02T08:00:00Z", "2026-12-02T09:00:00Z"),
    ];
    let days = agenda_days(&events, date(2026, 12, 1), date(2027, 1, 1), &kyiv());
    assert_eq!(
        days,
        vec![
            (date(2026, 12, 2), vec![1, 0, 2]),
            (date(2026, 12, 3), vec![1]),
        ]
    );
    let later = agenda_days(&events, date(2026, 12, 3), date(2027, 1, 1), &kyiv());
    assert_eq!(later, vec![(date(2026, 12, 3), vec![1])]);
}

// ------------------------------------------------- hidden calendars, masters

#[test]
fn hidden_calendars_and_series_masters_are_absent() {
    let dir = std::env::temp_dir().join(format!("astro-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("astro.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Microsoft,
            kind: Some(AccountKind::Work),
            remote_user_id: "u".to_owned(),
            email: "u@example.com".to_owned(),
            display_name: "U".to_owned(),
        })
        .unwrap();
    let calendar = |remote_id: &str| NewCalendar {
        remote_id: remote_id.to_owned(),
        name: remote_id.to_owned(),
        provider_color: "#3366cc".to_owned(),
        writable: true,
        default_reminders: None,
    };
    let shown = store.upsert_calendar(account, &calendar("shown")).unwrap();
    let hidden = store.upsert_calendar(account, &calendar("hidden")).unwrap();
    store.set_calendar_visible(hidden, false).unwrap();
    let at = |t: &str| EventTime::At(t.parse::<Timestamp>().unwrap());
    let new = |id: &str, kind| {
        NewEvent::timed(
            Some(id.to_owned()),
            kind,
            id,
            at("2026-12-01T09:00:00Z"),
            at("2026-12-01T10:00:00Z"),
        )
    };
    store
        .upsert_event(shown, &new("visible", EventKind::Single))
        .unwrap();
    store
        .upsert_event(shown, &new("master", EventKind::Master))
        .unwrap();
    store
        .upsert_event(hidden, &new("hidden", EventKind::Single))
        .unwrap();

    let week = period(ViewKind::Week, date(2026, 12, 1), Weekday::Monday);
    let events = store
        .events_in_period(week.start, week.end, &TimeZone::UTC)
        .unwrap();
    let grid = time_grid(&events, week, &TimeZone::UTC, 15);
    let titles: Vec<&str> = grid
        .blocks
        .iter()
        .map(|b| events[b.event].title.as_str())
        .collect();
    assert_eq!(titles, ["visible"]);

    // The layout never draws a master, even if one is passed in.
    let master = Event {
        kind: EventKind::Master,
        ..timed(9, "2026-12-01T09:00:00Z", "2026-12-01T10:00:00Z")
    };
    let masters = [master];
    assert!(
        time_grid(&masters, week, &TimeZone::UTC, 15)
            .blocks
            .is_empty()
    );
    let month = period(ViewKind::Month, date(2026, 12, 1), Weekday::Monday);
    assert!(
        month_weeks(&masters, month, &TimeZone::UTC)
            .iter()
            .all(Vec::is_empty)
    );
    assert!(agenda_days(&masters, week.start, week.end, &TimeZone::UTC).is_empty());
}
