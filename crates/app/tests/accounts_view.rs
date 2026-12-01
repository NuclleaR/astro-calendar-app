//! T053, T054: calendar colors and Google accounts in the sidebar (FR-002, FR-007, FR-012).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use astro_calendar::daemon_link::{DaemonLink, LinkConfig};
use astro_calendar::views::{CalendarApp, Clock};
use astro_core::ipc::{Command, Notice, PROTOCOL_VERSION, SocketName, decode_command, listen};
use astro_core::model::{AccountKind, NewAccount, NewCalendar, Provider};
use astro_core::store::Store;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Entity, Point, TestAppContext, Window, WindowBounds, WindowHandle,
    WindowOptions, hsla, px, size,
};
use jiff::tz::TimeZone;

type Commands = Arc<Mutex<Vec<Command>>>;

fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("astro-acc-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One Google account with one calendar; returns (db path, account id, calendar id).
fn fixture() -> (PathBuf, i64, i64) {
    let path = unique_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Google,
            kind: None::<AccountKind>,
            remote_user_id: "me@gmail.com".to_owned(),
            email: "me@gmail.com".to_owned(),
            display_name: "Me".to_owned(),
        })
        .unwrap();
    let calendar = store
        .upsert_calendar(
            account,
            &NewCalendar {
                remote_id: "me@gmail.com".to_owned(),
                name: "Me".to_owned(),
                provider_color: "#9fc6e7".to_owned(),
                writable: true,
                default_reminders: None,
            },
        )
        .unwrap();
    (path, account, calendar)
}

/// A daemon that answers `Hello` and records every later command.
fn fake_daemon() -> (SocketName, Commands) {
    let socket = if cfg!(windows) {
        SocketName::Namespaced(format!(
            "astro-acc-{}-{}",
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
    let clock = Clock::fixed(TimeZone::UTC, "2026-12-03T08:00:00Z".parse().unwrap());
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

/// Waits until the app has processed the daemon handshake.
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

/// Waits until the fake daemon received a command that matches.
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

#[gpui_kit::test]
fn connect_google_asks_the_daemon(cx: &mut TestAppContext) {
    let (path, _, _) = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &path, socket);
    wait_connected(cx, &app);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("connect-google", cx);
    })
    .unwrap();
    assert!(received(
        &commands,
        &Command::ConnectAccount {
            provider: Provider::Google
        }
    ));
}

#[gpui_kit::test]
fn disconnect_asks_for_confirmation_first(cx: &mut TestAppContext) {
    let (path, account, _) = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &path, socket);
    wait_connected(cx, &app);
    let disconnect = format!("disconnect-{account}");
    let confirm = format!("disconnect-confirm-{account}");
    let cancel = format!("disconnect-cancel-{account}");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(disconnect.clone(), cx);
        assert!(window.find(confirm.clone()).visible());
        window.click(cancel.clone(), cx);
        assert!(window.try_find(confirm.clone()).is_none());
    })
    .unwrap();
    // The window's own sync on open (FR-025) aside, nothing is sent before the user confirms.
    assert!(
        !commands
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::DisconnectAccount { .. })),
        "nothing is sent before the user confirms"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(disconnect.clone(), cx);
        window.click(confirm.clone(), cx);
    })
    .unwrap();
    assert!(received(
        &commands,
        &Command::DisconnectAccount {
            account_id: account
        }
    ));
}

#[gpui_kit::test]
fn a_picked_color_is_kept_and_reset_restores_the_provider_color(cx: &mut TestAppContext) {
    let (path, _, calendar) = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &path, socket);
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let picker = cx
        .read(|cx| app.read(cx).color_picker(calendar))
        .expect("a color picker per calendar");

    // Pure red, as a palette click would commit it.
    cx.update_window(window.into(), |_, window, cx| {
        picker.update(cx, |state, cx| {
            state.select_color(hsla(0., 1., 0.5, 1.), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    let stored = Store::open(&path)
        .unwrap()
        .calendar(calendar)
        .unwrap()
        .unwrap();
    assert_eq!(stored.color_override.as_deref(), Some("#ff0000"));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("color-reset-{calendar}"), cx);
    })
    .unwrap();
    let stored = Store::open(&path)
        .unwrap()
        .calendar(calendar)
        .unwrap()
        .unwrap();
    assert_eq!(stored.color_override, None);
    assert_eq!(stored.color(), "#9fc6e7");
}
