//! T102: the tray icon on Linux: StatusNotifierItem + DBusMenu on the session bus (research R17).
//!
//! Each test starts its own `dbus-daemon`; the tests are skipped when it is not installed.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use astro_core::ipc::{Command, Connection as AppConnection, Notice, PROTOCOL_VERSION};
use astro_core::ipc::{connect, decode_notice, socket_name};
use astro_core::model::Language;
use astro_daemon::lifecycle::TrayAction;
use astro_daemon::tray::{Bus, MenuLabels, Tray, menu_labels};
use dbus::arg::{PropMap, RefArg, Variant, prop_cast};
use dbus::blocking::Connection;
use dbus::channel::{MatchingReceiver, Sender};
use dbus::message::MatchRule;

const TIMEOUT: Duration = Duration::from_secs(5);
const MENU: &str = "com.canonical.dbusmenu";
const ITEM: &str = "org.kde.StatusNotifierItem";

/// A private session bus, stopped on drop.
struct PrivateBus {
    child: Child,
    address: String,
}

impl PrivateBus {
    /// `None` when `dbus-daemon` is not installed.
    fn start() -> Option<PrivateBus> {
        let child = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(e) => {
                eprintln!("skipped: cannot start dbus-daemon: {e}");
                return None;
            }
        };
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Some(PrivateBus {
            child,
            address: address.trim().to_owned(),
        })
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A fake `org.kde.StatusNotifierWatcher` (what Plasma provides) that records registrations.
struct FakeWatcher {
    registered: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeWatcher {
    fn start(address: &str) -> FakeWatcher {
        let conn = Connection::new_address(address).unwrap();
        conn.request_name("org.kde.StatusNotifierWatcher", false, true, true)
            .unwrap();
        let registered: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = Arc::clone(&registered);
        conn.start_receive(
            MatchRule::new_method_call(),
            Box::new(move |msg, conn| {
                if msg.member().as_deref() == Some("RegisterStatusNotifierItem") {
                    let service: String = msg.read1().unwrap();
                    sink.lock().unwrap().push(service);
                    let _ = conn.send(msg.method_return());
                } else if let Some(reply) = dbus::channel::default_reply(&msg) {
                    let _ = conn.send(reply);
                }
                true
            }),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                conn.process(Duration::from_millis(20)).unwrap();
            }
        });
        FakeWatcher {
            registered,
            stop,
            thread: Some(thread),
        }
    }

    /// The service name of the first registered item.
    fn wait_for_item(&self, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(service) = self.registered.lock().unwrap().first() {
                return service.clone();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no item registered with the watcher");
    }
}

impl Drop for FakeWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting until {what}");
}

/// Starts a tray whose menu clicks go to the returned channel.
fn start_tray(address: &str, labels: MenuLabels) -> (Tray, mpsc::Receiver<TrayAction>) {
    let (tx, rx) = mpsc::channel();
    let tray = Tray::start(Bus::Address(address.to_owned()), labels, move |action| {
        let _ = tx.send(action);
    })
    .unwrap();
    (tray, rx)
}

/// (revision, [(item id, label)]) of the exported menu.
fn read_menu(conn: &Connection, service: &str) -> (u32, Vec<(i32, String)>) {
    let menu = conn.with_proxy(service, "/MenuBar", TIMEOUT);
    type Layout = (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>);
    let (revision, (root, _, children)): (u32, Layout) = menu
        .method_call(MENU, "GetLayout", (0i32, -1i32, Vec::<String>::new()))
        .unwrap();
    assert_eq!(root, 0);
    let ids: Vec<i32> = children
        .iter()
        .map(|child| child.0.as_iter().unwrap().next().unwrap().as_i64().unwrap() as i32)
        .collect();
    let (items,): (Vec<(i32, PropMap)>,) = menu
        .method_call(MENU, "GetGroupProperties", (ids, vec!["label".to_owned()]))
        .unwrap();
    let labels = items
        .into_iter()
        .map(|(id, props)| (id, prop_cast::<String>(&props, "label").unwrap().clone()))
        .collect();
    (revision, labels)
}

fn click(conn: &Connection, service: &str, id: i32) {
    let menu = conn.with_proxy(service, "/MenuBar", TIMEOUT);
    let () = menu
        .method_call(MENU, "Event", (id, "clicked", Variant(0i32), 0u32))
        .unwrap();
}

fn item_property(conn: &Connection, service: &str, name: &str) -> Variant<Box<dyn RefArg>> {
    let item = conn.with_proxy(service, "/StatusNotifierItem", TIMEOUT);
    let (value,): (Variant<Box<dyn RefArg>>,) = item
        .method_call("org.freedesktop.DBus.Properties", "Get", (ITEM, name))
        .unwrap();
    value
}

#[test]
fn menu_texts_follow_the_ui_language() {
    assert_eq!(
        menu_labels(Language::En),
        MenuLabels {
            open_calendar: "Open calendar".to_owned(),
            quit: "Quit".to_owned(),
        }
    );
    assert_eq!(
        menu_labels(Language::Uk),
        MenuLabels {
            open_calendar: "Відкрити календар".to_owned(),
            quit: "Вийти".to_owned(),
        }
    );
}

#[test]
fn the_item_registers_and_menu_clicks_reach_the_actions() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let watcher = FakeWatcher::start(&bus.address);
    let (tray, actions) = start_tray(&bus.address, menu_labels(Language::En));
    let service = watcher.wait_for_item(TIMEOUT);
    eventually("the tray is shown", || tray.is_shown());

    let conn = Connection::new_address(&bus.address).unwrap();
    let (_, labels) = read_menu(&conn, &service);
    assert_eq!(
        labels,
        vec![(1, "Open calendar".to_owned()), (2, "Quit".to_owned())]
    );
    assert_eq!(
        item_property(&conn, &service, "Menu").0.as_str(),
        Some("/MenuBar")
    );
    assert_eq!(
        item_property(&conn, &service, "ItemIsMenu").0.as_i64(),
        Some(0),
        "the right button opens the menu, a click opens the calendar"
    );
    assert_eq!(
        item_property(&conn, &service, "Title").0.as_str(),
        Some("Astro Calendar")
    );
    let tooltip = item_property(&conn, &service, "ToolTip");
    let tooltip_title = tooltip.0.as_iter().unwrap().nth(2).unwrap();
    assert_eq!(tooltip_title.as_str(), Some("Astro Calendar"));

    click(&conn, &service, 1);
    assert_eq!(actions.recv_timeout(TIMEOUT), Ok(TrayAction::OpenCalendar));
    click(&conn, &service, 2);
    assert_eq!(actions.recv_timeout(TIMEOUT), Ok(TrayAction::Quit));
}

/// A left click on the icon opens the calendar (owner, 2026-12-01).
#[test]
fn a_click_on_the_icon_opens_the_calendar() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let watcher = FakeWatcher::start(&bus.address);
    let (_tray, actions) = start_tray(&bus.address, menu_labels(Language::En));
    let service = watcher.wait_for_item(TIMEOUT);
    let conn = Connection::new_address(&bus.address).unwrap();
    let item = conn.with_proxy(&service, "/StatusNotifierItem", TIMEOUT);
    let () = item.method_call(ITEM, "Activate", (0i32, 0i32)).unwrap();
    assert_eq!(actions.recv_timeout(TIMEOUT), Ok(TrayAction::OpenCalendar));
}

#[test]
fn the_item_waits_for_a_watcher_that_starts_later() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let (tray, _actions) = start_tray(&bus.address, menu_labels(Language::En));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!tray.is_shown(), "no tray without a watcher");

    let watcher = FakeWatcher::start(&bus.address);
    watcher.wait_for_item(TIMEOUT);
    eventually("the tray is shown", || tray.is_shown());

    drop(watcher);
    eventually("the tray is hidden", || !tray.is_shown());
}

#[test]
fn new_labels_reach_the_menu() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let watcher = FakeWatcher::start(&bus.address);
    let (tray, _actions) = start_tray(&bus.address, menu_labels(Language::En));
    let service = watcher.wait_for_item(TIMEOUT);
    let conn = Connection::new_address(&bus.address).unwrap();
    let (before, _) = read_menu(&conn, &service);

    tray.set_labels(menu_labels(Language::Uk));
    eventually("the menu is in Ukrainian", || {
        read_menu(&conn, &service).1
            == vec![(1, "Відкрити календар".to_owned()), (2, "Вийти".to_owned())]
    });
    assert!(
        read_menu(&conn, &service).0 > before,
        "a new layout revision"
    );
}

/// Kills the child process if a test fails before it exits.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn open_app(home: &std::path::Path) -> AppConnection {
    let name = socket_name(&home.join("astro-calendar")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(mut conn) = connect(&name) {
            conn.send(&Command::Hello {
                version: PROTOCOL_VERSION,
            })
            .unwrap();
            if conn.recv_line().unwrap().is_some() {
                return conn;
            }
        }
        assert!(Instant::now() < deadline, "the daemon did not answer");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// FR-022, FR-044 end to end: the real binary keeps running with its tray icon after the
/// window closes, and "Quit" sends `Quit` to the app and stops it.
#[test]
fn the_daemon_binary_runs_with_its_tray_until_quit() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let watcher = FakeWatcher::start(&bus.address);
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // Short, so the socket path fits the Unix limit.
    let home = PathBuf::from(format!(
        "/tmp/astro-tr-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut daemon = Running(
        std::process::Command::new(env!("CARGO_BIN_EXE_astro-daemon"))
            .env("XDG_DATA_HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let service = watcher.wait_for_item(Duration::from_secs(20));

    drop(open_app(&home));
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        daemon.0.try_wait().unwrap().is_none(),
        "the daemon keeps running with its tray icon"
    );

    let mut app = open_app(&home);
    let conn = Connection::new_address(&bus.address).unwrap();
    click(&conn, &service, 2);
    let mut got_quit = false;
    while let Ok(Some(line)) = app.recv_line() {
        if decode_notice(&line) == Some(Notice::Quit) {
            got_quit = true;
            break;
        }
    }
    assert!(got_quit, "the app is told to quit");
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = daemon.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the daemon did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&home);
}
