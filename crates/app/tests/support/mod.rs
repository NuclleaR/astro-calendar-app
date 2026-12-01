//! Shared helpers for the app's window tests: a fake daemon, a window on a fixed clock, and
//! clicks and typing by element id.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use astro_calendar::daemon_link::{DaemonLink, LinkConfig};
use astro_calendar::views::{CalendarApp, Clock};
use astro_core::ipc::{Command, Notice, PROTOCOL_VERSION, SocketName, decode_command, listen};
use astro_core::store::Store;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Entity, Point, TestAppContext, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use jiff::tz::TimeZone;

pub type Commands = Arc<Mutex<Vec<Command>>>;

pub fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("astro-app-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A daemon that answers `Hello`, records every later command, and answers a command with
/// what `reply` returns.
pub fn fake_daemon_replying(
    reply: impl Fn(&Command) -> Option<Notice> + Send + 'static,
) -> (SocketName, Commands) {
    let socket = SocketName::File(unique_dir().join("d.sock"));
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
                Some(command) => {
                    if let Some(notice) = reply(&command) {
                        conn.send(&notice).unwrap();
                    }
                    sink.lock().unwrap().push(command);
                }
                None => {}
            }
        }
    });
    (socket, commands)
}

/// A daemon that answers `Hello` and records every later command.
pub fn fake_daemon() -> (SocketName, Commands) {
    let socket = if cfg!(windows) {
        SocketName::Namespaced(format!(
            "astro-app-test-{}-{}",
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

pub fn open(
    cx: &mut TestAppContext,
    path: &Path,
    socket: SocketName,
) -> (WindowHandle<Root>, Entity<CalendarApp>) {
    open_at(cx, path, socket, "2026-12-01T08:00:00Z")
}

/// Opens the window on a fixed clock (UTC).
pub fn open_at(
    cx: &mut TestAppContext,
    path: &Path,
    socket: SocketName,
    now: &str,
) -> (WindowHandle<Root>, Entity<CalendarApp>) {
    let store = Store::open(path).unwrap();
    let (link, events) = DaemonLink::start(LinkConfig {
        socket,
        retry: Duration::from_millis(20),
        start_daemon: Box::new(|| {}),
    });
    let clock = Clock::fixed(TimeZone::UTC, now.parse().unwrap());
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

pub fn wait_connected(cx: &mut TestAppContext, app: &Entity<CalendarApp>) {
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

pub fn received(commands: &Commands, wanted: &Command) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if commands.lock().unwrap().contains(wanted) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Opens the details of an event the way a click on it does.
pub fn open_event(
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

pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) {
    let id = id.to_owned();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

pub fn shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) -> bool {
    let id = id.to_owned();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

pub fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str, text: &str) {
    click(cx, window, id);
    let text = text.to_owned();
    cx.update_window(window.into(), |_, window, cx| window.input(&text, cx))
        .unwrap();
    cx.run_until_parked();
}
