//! T085: unsent changes, conflicts and periods outside the local copy (FR-030, FR-032,
//! FR-033).
#![cfg(unix)]

mod support;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use astro_core::ipc::{Command, Keep, Notice};
use astro_core::model::{
    AccountKind, ChangeScope, ChangeState, EventDraft, EventKind, EventSnapshot, EventTime,
    NewAccount, NewCalendar, NewEvent, Provider,
};
use astro_core::store::Store;
use gpui_kit::TestAppContext;
use jiff::Timestamp;
use support::{
    click, fake_daemon, fake_daemon_replying, open, received, shown, unique_dir, wait_connected,
};

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

struct Fixture {
    path: PathBuf,
    account: i64,
    calendar: i64,
    /// A synced event "Standup" on 2 December, 09:00.
    synced: i64,
    /// A synced event "Review" on 3 December, 09:00.
    other: i64,
}

fn fixture() -> Fixture {
    let path = unique_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Microsoft,
            kind: Some(AccountKind::Work),
            remote_user_id: "u1".to_owned(),
            email: "me@example.com".to_owned(),
            display_name: "Me".to_owned(),
        })
        .unwrap();
    let calendar = store
        .upsert_calendar(
            account,
            &NewCalendar {
                remote_id: "Work".to_owned(),
                name: "Work".to_owned(),
                provider_color: "#3366cc".to_owned(),
                writable: true,
                default_reminders: None,
            },
        )
        .unwrap();
    let event = |id: &str, day: u8| {
        let mut event = NewEvent::timed(
            Some(id.to_owned()),
            EventKind::Single,
            id,
            at(&format!("2026-12-{day:02}T09:00:00Z")),
            at(&format!("2026-12-{day:02}T10:00:00Z")),
        );
        event.etag = Some("v0".to_owned());
        event
    };
    let synced = store.upsert_event(calendar, &event("Standup", 2)).unwrap();
    let other = store.upsert_event(calendar, &event("Review", 3)).unwrap();
    Fixture {
        path,
        account,
        calendar,
        synced,
        other,
    }
}

fn draft(title: &str) -> EventDraft {
    EventDraft {
        title: title.to_owned(),
        all_day: false,
        start: at("2026-12-02T09:00:00Z"),
        end: at("2026-12-02T10:00:00Z"),
        time_zone: None,
        location: String::new(),
        description: String::new(),
        repeat: None,
        attendees: Vec::new(),
    }
}

#[gpui_kit::test]
fn unsent_events_carry_a_mark(cx: &mut TestAppContext) {
    let f = fixture();
    Store::open(&f.path)
        .unwrap()
        .queue_update(f.synced, ChangeScope::None, &draft("Standup, moved"))
        .unwrap();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &f.path, socket);
    assert!(shown(
        cx,
        window,
        &format!("event-{}-grid-not-sent", f.synced)
    ));
    assert!(!shown(
        cx,
        window,
        &format!("event-{}-grid-not-sent", f.other)
    ));
}

/// A conflict on "Standup": the user moved it, the provider renamed it.
fn conflict(f: &Fixture) -> i64 {
    let store = Store::open(&f.path).unwrap();
    let change = store
        .queue_update(f.synced, ChangeScope::None, &draft("Standup, mine"))
        .unwrap();
    let mut theirs = NewEvent::timed(
        Some("Standup".to_owned()),
        EventKind::Single,
        "Standup, theirs",
        at("2026-12-02T11:00:00Z"),
        at("2026-12-02T12:00:00Z"),
    );
    theirs.etag = Some("v9".to_owned());
    store
        .record_conflict(
            change,
            Some(&EventSnapshot {
                event: theirs,
                attendees: Vec::new(),
            }),
            "2026-12-01T07:00:00Z".parse().unwrap(),
        )
        .unwrap();
    change
}

#[gpui_kit::test]
fn the_conflict_dialog_shows_both_versions_and_sends_the_choice(cx: &mut TestAppContext) {
    let f = fixture();
    let change = conflict(&f);
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    wait_connected(cx, &app);
    click(cx, window, &format!("conflict-open-{change}"));
    assert!(shown(cx, window, "conflict-mine"));
    assert!(shown(cx, window, "conflict-theirs"));
    click(cx, window, "conflict-keep-theirs");
    assert!(received(
        &commands,
        &Command::ResolveConflict {
            pending_change_id: change,
            keep: Keep::Theirs,
        }
    ));
}

#[gpui_kit::test]
fn without_the_daemon_the_choice_is_applied_locally(cx: &mut TestAppContext) {
    let f = fixture();
    let change = conflict(&f);
    // No daemon listens on this socket.
    let socket = astro_core::ipc::SocketName::File(unique_dir().join("none.sock"));
    let (window, _app) = open(cx, &f.path, socket);
    click(cx, window, &format!("conflict-open-{change}"));
    click(cx, window, "conflict-keep-mine");
    let stored = Store::open(&f.path)
        .unwrap()
        .pending_change(change)
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, ChangeState::Queued);
    assert_eq!(stored.base_etag.as_deref(), Some("v9"));
}

#[gpui_kit::test]
fn failed_changes_are_listed_and_can_be_dismissed(cx: &mut TestAppContext) {
    let f = fixture();
    let store = Store::open(&f.path).unwrap();
    let change = store.queue_delete(f.other, ChangeScope::None).unwrap();
    store
        .set_change_state(change, ChangeState::Failed, Some("not allowed"))
        .unwrap();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &f.path, socket);
    assert!(shown(cx, window, &format!("failed-{change}")));
    click(cx, window, &format!("failed-dismiss-{change}"));
    assert!(!shown(cx, window, &format!("failed-{change}")));
    assert!(store.pending_changes(f.account).unwrap().is_empty());
    let _ = f.calendar;
}

#[gpui_kit::test]
fn a_period_outside_the_copy_shows_not_available_offline(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, commands) = fake_daemon_replying(|command| match command {
        Command::FetchRange { start, end } => Some(Notice::RangeUnavailable {
            start: *start,
            end: *end,
            reason: "offline".to_owned(),
        }),
        _ => None,
    });
    // The daemon's answer wakes the app's task from outside the test scheduler (real socket).
    cx.executor().allow_parking();
    let (window, app) = open(cx, &f.path, socket);
    wait_connected(cx, &app);
    click(cx, window, "view-month");
    // Four months ahead of 1 December 2026 is outside today ± 3 months.
    for _ in 0..4 {
        click(cx, window, "nav-next");
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !shown(cx, window, "range-unavailable") {
        assert!(Instant::now() < deadline, "no \"not available offline\"");
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
    }
    assert!(
        commands
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::FetchRange { .. }))
    );
}
