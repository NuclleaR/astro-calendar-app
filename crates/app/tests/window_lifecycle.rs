//! T103: the app ends with its window, and follows the tray's `Quit` and `ShowWindow`
//! (FR-044, SC-009, contracts/ipc.md).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use astro_calendar::daemon_link::{DaemonLink, LinkConfig, LinkEvent};
use astro_calendar::views::{CalendarApp, Clock, quit_with_last_window};
use astro_core::ipc::{Notice, PROTOCOL_VERSION, SocketName, listen};
use astro_core::store::Store;
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, TestAppContext, VisualTestContext, Window, WindowOptions,
};
use jiff::tz::TimeZone;

fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("astro-wl-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A daemon that answers `Hello`, then sends each notice the test pushes. Dropping the
/// sender closes the connection, as a daemon that exits.
fn fake_daemon() -> (SocketName, mpsc::Sender<Notice>) {
    let dir = unique_dir();
    let socket = if cfg!(windows) {
        SocketName::Namespaced(format!("astro-wl-{}", dir.display().to_string().len()))
    } else {
        SocketName::File(dir.join("d.sock"))
    };
    let listener = listen(&socket).unwrap();
    let (tx, rx) = mpsc::channel::<Notice>();
    std::thread::spawn(move || {
        let mut conn = listener.accept().unwrap();
        conn.recv_line().unwrap();
        conn.send(&Notice::Welcome {
            version: PROTOCOL_VERSION,
        })
        .unwrap();
        for notice in rx {
            conn.send(&notice).unwrap();
        }
    });
    (socket, tx)
}

fn counting_link(socket: SocketName, starts: &Arc<AtomicUsize>) -> LinkConfig {
    let starts = Arc::clone(starts);
    LinkConfig {
        socket,
        retry: Duration::from_millis(20),
        start_daemon: Box::new(move || {
            starts.fetch_add(1, Ordering::SeqCst);
        }),
    }
}

fn open(
    cx: &mut TestAppContext,
    socket: SocketName,
    starts: &Arc<AtomicUsize>,
) -> (AnyWindowHandle, Entity<CalendarApp>) {
    // The link thread wakes the app's task from outside the test scheduler (real socket I/O).
    cx.executor().allow_parking();
    let store = Store::open(&unique_dir().join("astro.db")).unwrap();
    let (link, events) = DaemonLink::start(counting_link(socket, starts));
    let clock = Clock::fixed(TimeZone::UTC, "2026-12-03T08:00:00Z".parse().unwrap());
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window: &mut Window, cx| {
            cx.new(|cx| CalendarApp::new(store, link, events, clock, window, cx))
        })
        .unwrap()
    })
}

/// Counts calls of the quit hook.
fn count_quits(cx: &mut TestAppContext) -> Rc<Cell<usize>> {
    let quits = Rc::new(Cell::new(0));
    let counter = Rc::clone(&quits);
    cx.update(|cx| quit_with_last_window(cx, move |_| counter.set(counter.get() + 1)));
    quits
}

fn wait_until(cx: &mut TestAppContext, what: &str, check: impl Fn(&mut TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        if check(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting until {what}");
}

fn wait_connected(cx: &mut TestAppContext, app: &Entity<CalendarApp>) {
    wait_until(cx, "the app is connected", |cx| {
        cx.read(|cx| app.read(cx).is_connected())
    });
}

#[gpui_kit::test]
fn closing_the_window_ends_the_app(cx: &mut TestAppContext) {
    let (socket, _daemon) = fake_daemon();
    let (window, _app) = open(cx, socket, &Arc::default());
    let quits = count_quits(cx);
    assert_eq!(quits.get(), 0);

    // What the platform does when the user closes the window.
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert_eq!(quits.get(), 1);
}

#[gpui_kit::test]
fn quit_closes_the_window_and_ends_the_app(cx: &mut TestAppContext) {
    let (socket, daemon) = fake_daemon();
    let (_window, app) = open(cx, socket, &Arc::default());
    let quits = count_quits(cx);
    wait_connected(cx, &app);

    daemon.send(Notice::Quit).unwrap();
    // The daemon exits right after it sends `Quit`.
    drop(daemon);
    wait_until(cx, "the window is closed", |cx| cx.windows().is_empty());
    assert_eq!(quits.get(), 1);
}

#[gpui_kit::test]
fn show_window_brings_the_window_to_the_front(cx: &mut TestAppContext) {
    let (socket, daemon) = fake_daemon();
    let (window, app) = open(cx, socket, &Arc::default());
    wait_connected(cx, &app);
    VisualTestContext::from_window(window, cx).deactivate_window();
    assert_ne!(cx.update(|cx| cx.active_window()), Some(window));

    daemon.send(Notice::ShowWindow).unwrap();
    wait_until(cx, "the window is active", |cx| {
        cx.update(|cx| cx.active_window()) == Some(window)
    });
}

/// Between `Quit` and the end of the app, the link must not start the daemon again.
#[test]
fn after_quit_the_link_does_not_start_the_daemon_again() {
    let (socket, daemon) = fake_daemon();
    let starts = Arc::new(AtomicUsize::new(0));
    let (_link, events) = DaemonLink::start(counting_link(socket, &starts));
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Some(LinkEvent::Connected)
    );
    daemon.send(Notice::Quit).unwrap();
    drop(daemon);
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Some(LinkEvent::Notice(Notice::Quit))
    );
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Some(LinkEvent::Disconnected)
    );
    // The link stops: its queue closes at once, and no daemon start happens.
    let waited = Instant::now();
    assert_eq!(events.recv_timeout(Duration::from_secs(5)), None);
    assert!(
        waited.elapsed() < Duration::from_secs(4),
        "the queue closed"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}
