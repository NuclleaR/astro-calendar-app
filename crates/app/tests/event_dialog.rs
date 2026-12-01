//! T060: the event dialog and its prompts (FR-014 … FR-017, FR-037).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use astro_calendar::daemon_link::{DaemonLink, LinkConfig};
use astro_calendar::views::{CalendarApp, Clock};
use astro_core::ipc::{Command, Notice, PROTOCOL_VERSION, SocketName, decode_command, listen};
use astro_core::model::{
    AccountKind, ChangeOp, ChangeScope, EventKind, EventTime, NewAccount, NewCalendar, NewEvent,
    PendingChange, Provider,
};
use astro_core::store::Store;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Entity, Point, TestAppContext, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;

type Commands = Arc<Mutex<Vec<Command>>>;

fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("astro-dlg-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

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

/// A daemon that answers `Hello` and records every later command.
fn fake_daemon() -> (SocketName, Commands) {
    let socket = if cfg!(windows) {
        SocketName::Namespaced(format!(
            "astro-dlg-{}-{}",
            std::process::id(),
            unique_dir().display().to_string().len()
        ))
    } else {
        SocketName::File(unique_dir().join("d.sock"))
    };
    let listener = listen(&socket).unwrap();
    let commands: Commands = Arc::default();
    let sink = Arc::clone(&commands);
    std::thread::spawn(move || {
        let mut conn = listener.accept().unwrap();
        while let Ok(Some(line)) = conn.recv_line() {
            match decode_command(&line) {
                Some(Command::Hello { .. }) => conn
                    .send(&Notice::Welcome {
                        version: PROTOCOL_VERSION,
                    })
                    .unwrap(),
                Some(command) => sink.lock().unwrap().push(command),
                None => {}
            }
        }
    });
    (socket, commands)
}

fn open(
    cx: &mut TestAppContext,
    path: &Path,
    socket: SocketName,
) -> (WindowHandle<Root>, Entity<CalendarApp>) {
    let store = Store::open(path).unwrap();
    let (link, events) = DaemonLink::start(LinkConfig {
        socket,
        retry: Duration::from_millis(20),
        start_daemon: Box::new(|| {}),
    });
    let clock = Clock::fixed(TimeZone::UTC, "2026-12-01T08:00:00Z".parse().unwrap());
    cx.update(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1400.), px(1000.)),
        };
        let (window, app) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window: &mut Window, cx| {
                cx.new(|cx| CalendarApp::new(store, link, events, clock, window, cx))
            },
        )
        .unwrap();
        (window.downcast::<Root>().unwrap(), app)
    })
}

fn wait_connected(cx: &mut TestAppContext, app: &Entity<CalendarApp>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        if cx.read(|cx| app.read(cx).is_connected()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the app did not connect to the fake daemon");
}

fn received(commands: &Commands, wanted: &Command) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if commands.lock().unwrap().contains(wanted) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn changes(f: &Fixture) -> Vec<PendingChange> {
    Store::open(&f.path)
        .unwrap()
        .pending_changes(f.account)
        .unwrap()
}

/// Opens the details of an event the way a click on it does.
fn open_event(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    app: &Entity<CalendarApp>,
    event: i64,
) {
    cx.update_window(window.into(), |_, window, cx| {
        app.update(cx, |app, cx| app.open_event(event, window, cx));
        window.render_frame(cx);
    })
    .unwrap();
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) {
    let id = id.to_owned();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) -> bool {
    let id = id.to_owned();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str, text: &str) {
    click(cx, window, id);
    let text = text.to_owned();
    cx.update_window(window.into(), |_, window, cx| window.input(&text, cx))
        .unwrap();
    cx.run_until_parked();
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
