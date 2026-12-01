//! T060: the event dialog and its prompts (FR-014 … FR-017, FR-037).

mod support;

use std::path::PathBuf;

use astro_core::ipc::Command;
use astro_core::model::{
    AccountKind, ChangeOp, ChangeScope, EventKind, EventTime, NewAccount, NewCalendar, NewEvent,
    PendingChange, Provider,
};
use astro_core::store::Store;
use gpui_kit::TestAppContext;
use jiff::Timestamp;
use support::{
    click, fake_daemon, open, open_event, received, shown, type_into, unique_dir, wait_connected,
};

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

struct Fixture {
    path: PathBuf,
    account: i64,
    writable: i64,
    single: i64,
    first_occurrence: i64,
    last_occurrence: i64,
    foreign: i64,
}

/// A writable calendar with a single event and a weekly series (an occurrence on 1 and
/// 15 December, a changed one on 8 December), and a read-only calendar with one event.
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
    let calendar = |remote_id: &str, writable: bool| NewCalendar {
        remote_id: remote_id.to_owned(),
        name: remote_id.to_owned(),
        provider_color: "#3366cc".to_owned(),
        writable,
        default_reminders: None,
    };
    let writable = store
        .upsert_calendar(account, &calendar("Work", true))
        .unwrap();
    let read_only = store
        .upsert_calendar(account, &calendar("Holidays", false))
        .unwrap();
    let event = |remote_id: &str, kind: EventKind, day: u8| {
        let start = format!("2026-12-{day:02}T09:00:00Z");
        let end = format!("2026-12-{day:02}T10:00:00Z");
        let mut event = NewEvent::timed(
            Some(remote_id.to_owned()),
            kind,
            remote_id,
            at(&start),
            at(&end),
        );
        if kind != EventKind::Single {
            event.series_remote_id = Some("series".to_owned());
            event.original_start = Some(at(&start));
        }
        event
    };
    let single = store
        .upsert_event(writable, &event("Standup", EventKind::Single, 2))
        .unwrap();
    let mut master = event("series", EventKind::Master, 1);
    master.series_remote_id = None;
    master.original_start = None;
    store.upsert_event(writable, &master).unwrap();
    let first_occurrence = store
        .upsert_event(writable, &event("Weekly", EventKind::Occurrence, 1))
        .unwrap();
    store
        .upsert_event(writable, &event("Changed", EventKind::Exception, 8))
        .unwrap();
    let last_occurrence = store
        .upsert_event(writable, &event("Weekly 15", EventKind::Occurrence, 15))
        .unwrap();
    let foreign = store
        .upsert_event(read_only, &event("Holiday", EventKind::Single, 3))
        .unwrap();
    Fixture {
        path,
        account,
        writable,
        single,
        first_occurrence,
        last_occurrence,
        foreign,
    }
}

fn changes(f: &Fixture) -> Vec<PendingChange> {
    Store::open(&f.path)
        .unwrap()
        .pending_changes(f.account)
        .unwrap()
}

#[gpui_kit::test]
fn the_dialog_has_every_field(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &f.path, socket);
    click(cx, window, "new-event");
    for id in [
        "event-title",
        "event-start",
        "event-end",
        "event-all-day",
        "event-location",
        "event-description",
        "event-repeat-none",
        "event-repeat-weekly",
        "event-attendees",
        "event-save",
        "event-cancel",
    ] {
        assert!(shown(cx, window, id), "{id} is missing");
    }
    assert!(shown(cx, window, &format!("event-calendar-{}", f.writable)));
}

#[gpui_kit::test]
fn a_new_event_is_queued_and_the_daemon_told(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    wait_connected(cx, &app);
    click(cx, window, "new-event");
    type_into(cx, window, "event-title", "Lunch");
    click(cx, window, "event-repeat-weekly");
    click(cx, window, "event-save");

    let queued = changes(&f);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].op, ChangeOp::Create);
    let draft = queued[0].draft().unwrap();
    assert_eq!(draft.title, "Lunch");
    assert_eq!(draft.repeat, Some(astro_core::model::Repeat::Weekly));
    assert!(received(&commands, &Command::ChangesQueued));
    assert!(!shown(cx, window, "event-save"), "the dialog closes");
}

#[gpui_kit::test]
fn read_only_events_offer_no_edit_or_delete(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.foreign);
    assert!(shown(cx, window, "event-details"));
    assert!(!shown(cx, window, "event-edit"));
    assert!(!shown(cx, window, "event-delete"));

    open_event(cx, window, &app, f.single);
    assert!(shown(cx, window, "event-edit"));
    assert!(shown(cx, window, "event-delete"));
}

#[gpui_kit::test]
fn a_click_on_an_event_opens_its_details(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, _app) = open(cx, &f.path, socket);
    click(cx, window, &format!("event-{}-grid", f.single));
    assert!(shown(cx, window, "event-details"));
}

#[gpui_kit::test]
fn delete_asks_first(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    wait_connected(cx, &app);
    open_event(cx, window, &app, f.single);
    click(cx, window, "event-delete");
    assert!(shown(cx, window, "delete-confirm"));
    click(cx, window, "delete-cancel");
    assert!(
        changes(&f).is_empty(),
        "nothing is deleted before the user confirms"
    );

    click(cx, window, "event-delete");
    click(cx, window, "delete-confirm");
    let queued = changes(&f);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].op, ChangeOp::Delete);
    assert_eq!(queued[0].event_id, f.single);
    assert!(received(&commands, &Command::ChangesQueued));
}

#[gpui_kit::test]
fn a_recurring_edit_offers_three_scopes(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.last_occurrence);
    click(cx, window, "event-edit");
    type_into(cx, window, "event-title", "!");
    click(cx, window, "event-save");
    for id in ["scope-this", "scope-following", "scope-series"] {
        assert!(shown(cx, window, id), "{id} is missing");
    }
    assert!(changes(&f).is_empty());
    click(cx, window, "scope-this");
    let queued = changes(&f);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].op, ChangeOp::Update);
    assert_eq!(queued[0].scope, ChangeScope::This);
    assert_eq!(queued[0].draft().unwrap().title, "Weekly 15!");
}

#[gpui_kit::test]
fn a_recurring_delete_offers_three_scopes(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.last_occurrence);
    click(cx, window, "event-delete");
    for id in ["scope-this", "scope-following", "scope-series"] {
        assert!(shown(cx, window, id), "{id} is missing");
    }
    click(cx, window, "scope-series");
    click(cx, window, "delete-confirm");
    let queued = changes(&f);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].op, ChangeOp::Delete);
    assert_eq!(queued[0].scope, ChangeScope::Series);
}

#[gpui_kit::test]
fn the_fr037_warning_blocks_the_change_until_confirmed(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.first_occurrence);
    click(cx, window, "event-edit");
    type_into(cx, window, "event-title", "!");
    click(cx, window, "event-save");
    click(cx, window, "scope-following");
    assert!(shown(cx, window, "series-warning"));
    assert!(
        changes(&f).is_empty(),
        "nothing is queued before the user confirms"
    );

    click(cx, window, "series-warning-cancel");
    assert!(!shown(cx, window, "series-warning"));
    assert!(changes(&f).is_empty());

    click(cx, window, "event-save");
    click(cx, window, "scope-following");
    click(cx, window, "series-warning-confirm");
    let queued = changes(&f);
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].scope, ChangeScope::Following);
}
