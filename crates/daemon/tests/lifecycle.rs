//! T101: the daemon's lifetime (FR-022, FR-044, research R17).

mod support;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use astro_core::ipc::{
    Command, Connection, Notice, PROTOCOL_VERSION, SocketName, connect, decode_notice, listen,
    socket_name,
};
use astro_daemon::lifecycle::{AppLauncher, Lifecycle, Next, TrayAction, app_path};
use astro_daemon::scheduler::Msg;
use astro_daemon::server::{Clients, serve};

struct Server {
    name: SocketName,
    clients: Clients,
    rx: mpsc::Receiver<Msg>,
}

fn start_server() -> Server {
    let name = socket_name(&support::temp_dir()).unwrap();
    let listener = listen(&name).unwrap();
    let clients = Clients::default();
    let (tx, rx) = mpsc::channel();
    let server_clients = clients.clone();
    std::thread::spawn(move || serve(listener, server_clients, tx));
    Server { name, clients, rx }
}

/// Connects an app and waits for the handshake, so the server has registered it.
fn open_app(name: &SocketName) -> Connection {
    let mut conn = connect(name).unwrap();
    conn.send(&Command::Hello {
        version: PROTOCOL_VERSION,
    })
    .unwrap();
    conn.recv_line().unwrap().unwrap();
    conn
}

/// Waits until the server reports that an app went away.
fn wait_disconnect(rx: &mpsc::Receiver<Msg>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Msg::AppDisconnected) = rx.recv_timeout(Duration::from_millis(100)) {
            return;
        }
    }
    panic!("the server did not report the disconnect");
}

fn next_notice(conn: &mut Connection) -> Option<Notice> {
    decode_notice(&conn.recv_line().unwrap().unwrap())
}

/// Counts app starts instead of starting a process.
#[derive(Clone, Default)]
struct CountingLauncher(Arc<AtomicUsize>);

impl CountingLauncher {
    fn starts(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl AppLauncher for CountingLauncher {
    fn launch(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn lifecycle(server: &Server, tray: bool, launcher: CountingLauncher) -> Lifecycle {
    Lifecycle::new(server.clients.clone(), move || tray, launcher)
}

#[test]
fn with_a_tray_the_daemon_keeps_running_after_the_last_app_disconnects() {
    let server = start_server();
    let mut lifecycle = lifecycle(&server, true, CountingLauncher::default());
    drop(open_app(&server.name));
    wait_disconnect(&server.rx);
    assert_eq!(lifecycle.app_disconnected(), Next::Run);
}

#[test]
fn without_a_tray_the_daemon_stops_when_the_last_app_disconnects() {
    let server = start_server();
    let mut lifecycle = lifecycle(&server, false, CountingLauncher::default());
    let first = open_app(&server.name);
    let second = open_app(&server.name);
    drop(first);
    wait_disconnect(&server.rx);
    assert_eq!(
        lifecycle.app_disconnected(),
        Next::Run,
        "one app is still connected"
    );
    drop(second);
    wait_disconnect(&server.rx);
    assert_eq!(lifecycle.app_disconnected(), Next::Stop);
}

#[test]
fn quit_sends_quit_to_every_app_and_stops_the_daemon() {
    let server = start_server();
    let mut lifecycle = lifecycle(&server, true, CountingLauncher::default());
    let mut a = open_app(&server.name);
    let mut b = open_app(&server.name);
    assert_eq!(lifecycle.tray_action(TrayAction::Quit), Next::Stop);
    assert_eq!(next_notice(&mut a), Some(Notice::Quit));
    assert_eq!(next_notice(&mut b), Some(Notice::Quit));
}

#[test]
fn open_calendar_brings_a_connected_app_to_the_front() {
    let server = start_server();
    let launcher = CountingLauncher::default();
    let mut lifecycle = lifecycle(&server, true, launcher.clone());
    let mut app = open_app(&server.name);
    assert_eq!(lifecycle.tray_action(TrayAction::OpenCalendar), Next::Run);
    assert_eq!(next_notice(&mut app), Some(Notice::ShowWindow));
    assert_eq!(launcher.starts(), 0, "no second app");
}

#[test]
fn open_calendar_starts_the_app_when_none_is_connected() {
    let server = start_server();
    let launcher = CountingLauncher::default();
    let mut lifecycle = lifecycle(&server, true, launcher.clone());
    assert_eq!(lifecycle.tray_action(TrayAction::OpenCalendar), Next::Run);
    assert_eq!(launcher.starts(), 1);
}

#[test]
fn the_app_binary_sits_next_to_the_daemon() {
    let daemon = PathBuf::from("/opt/astro/astro-daemon");
    assert_eq!(
        app_path(&daemon),
        PathBuf::from(format!(
            "/opt/astro/astro-calendar{}",
            std::env::consts::EXE_SUFFIX
        ))
    );
}

/// A second "Open calendar" while the started app is still running starts nothing.
#[cfg(unix)]
#[test]
fn the_app_starts_once_while_it_is_still_running() {
    use std::os::unix::fs::PermissionsExt;

    use astro_daemon::lifecycle::AppStarter;

    let dir = support::temp_dir();
    let log = dir.join("starts");
    let script = dir.join("astro-calendar");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho start >> '{}'\nsleep 1\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let starts = || {
        std::fs::read_to_string(&log)
            .map(|text| text.lines().count())
            .unwrap_or(0)
    };
    let wait_for = |count: usize| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while starts() < count && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        starts()
    };

    let mut starter = AppStarter::new(script.clone());
    starter.launch();
    starter.launch();
    assert_eq!(wait_for(1), 1);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(starts(), 1, "the second click started nothing");

    // The first app has exited by now, so a new click starts it again.
    starter.launch();
    assert_eq!(wait_for(2), 2);
}

/// Kills the child process if a test fails before it exits.
struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The real binary without a session bus has no tray: it exits with its last app (FR-044).
#[cfg(target_os = "linux")]
#[test]
fn the_daemon_binary_without_a_tray_exits_when_its_app_disconnects() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // Short, so the socket path fits the Unix limit.
    let home = PathBuf::from(format!(
        "/tmp/astro-lc-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut daemon = Running(
        std::process::Command::new(env!("CARGO_BIN_EXE_astro-daemon"))
            .env("XDG_DATA_HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/astro-test-bus",
            )
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let name = socket_name(&home.join("astro-calendar")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let app = loop {
        if let Ok(mut conn) = connect(&name) {
            conn.send(&Command::Hello {
                version: PROTOCOL_VERSION,
            })
            .unwrap();
            if conn.recv_line().unwrap().is_some() {
                break conn;
            }
        }
        assert!(Instant::now() < deadline, "the daemon did not start");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(daemon.0.try_wait().unwrap().is_none(), "runs with its app");

    drop(app);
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
