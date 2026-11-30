//! T029: the app ↔ daemon link (contracts/ipc.md "Connection").

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use astro_calendar::daemon_link::{DaemonLink, LinkConfig, LinkError, LinkEvent, daemon_path};
use astro_core::ipc::{
    Command, Connection, Notice, PROTOCOL_VERSION, SocketName, decode_command, listen,
};

const WAIT: Duration = Duration::from_secs(5);

fn temp_socket() -> SocketName {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    if cfg!(windows) {
        SocketName::Namespaced(format!("astro-link-test-{}-{n}", std::process::id()))
    } else {
        let dir = std::env::temp_dir().join(format!("astro-link-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        SocketName::File(dir.join("d.sock"))
    }
}

/// A fake daemon for one connection: answers `Hello`, runs `session`, then closes the socket.
fn fake_daemon(
    name: &SocketName,
    session: impl FnOnce(&mut Connection) + Send + 'static,
) -> JoinHandle<()> {
    let listener = listen(name).unwrap();
    std::thread::spawn(move || {
        let mut conn = listener.accept().unwrap();
        let hello = conn.recv_line().unwrap().unwrap();
        assert_eq!(
            decode_command(&hello),
            Some(Command::Hello {
                version: PROTOCOL_VERSION
            })
        );
        conn.send(&Notice::Welcome {
            version: PROTOCOL_VERSION,
        })
        .unwrap();
        session(&mut conn);
    })
}

fn config(socket: SocketName, start_daemon: impl FnMut() + Send + 'static) -> LinkConfig {
    LinkConfig {
        socket,
        retry: Duration::from_millis(20),
        start_daemon: Box::new(start_daemon),
    }
}

#[test]
fn daemon_binary_is_next_to_the_app() {
    let app = Path::new("/opt/astro/astro-calendar");
    let expected: PathBuf =
        format!("/opt/astro/astro-daemon{}", std::env::consts::EXE_SUFFIX).into();
    assert_eq!(daemon_path(app), expected);
}

#[test]
fn connects_with_a_handshake() {
    let socket = temp_socket();
    let daemon = fake_daemon(&socket, |conn| {
        // Keep the connection open until the app closes it.
        while let Ok(Some(_)) = conn.recv_line() {}
    });
    let (link, events) = DaemonLink::start(config(socket, || {}));
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Connected));
    drop(link);
    drop(daemon);
}

#[test]
fn starts_the_daemon_when_the_socket_is_missing() {
    let socket = temp_socket();
    let starts = Arc::new(AtomicUsize::new(0));
    let started = Arc::clone(&starts);
    let name = socket.clone();
    let handle: Arc<Mutex<Option<JoinHandle<()>>>> = Arc::default();
    let slot = Arc::clone(&handle);
    let (_link, events) = DaemonLink::start(config(socket, move || {
        if started.fetch_add(1, Ordering::SeqCst) == 0 {
            *slot.lock().unwrap() = Some(fake_daemon(&name, |conn| {
                while let Ok(Some(_)) = conn.recv_line() {}
            }));
        }
    }));
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Connected));
    assert!(starts.load(Ordering::SeqCst) >= 1);
}

#[test]
fn reconnects_after_a_daemon_restart() {
    let socket = temp_socket();
    let first = fake_daemon(&socket, |_| {});
    let (_link, events) = DaemonLink::start(config(socket.clone(), || {}));
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Connected));
    first.join().unwrap();
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Disconnected));

    let _second = fake_daemon(&socket, |conn| while let Ok(Some(_)) = conn.recv_line() {});
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Connected));
}

#[test]
fn notices_reach_the_app_and_data_changed_asks_for_a_store_reload() {
    let socket = temp_socket();
    let _daemon = fake_daemon(&socket, |conn| {
        conn.send(&Notice::DataChanged).unwrap();
        while let Ok(Some(_)) = conn.recv_line() {}
    });
    let (_link, events) = DaemonLink::start(config(socket, || {}));
    let connected = events.recv_timeout(WAIT).unwrap();
    assert!(
        connected.reloads_store(),
        "a new connection re-reads the store"
    );
    let changed = events.recv_timeout(WAIT).unwrap();
    assert_eq!(changed, LinkEvent::Notice(Notice::DataChanged));
    assert!(changed.reloads_store());
    assert!(!LinkEvent::Disconnected.reloads_store());
}

#[test]
fn commands_reach_the_daemon() {
    let socket = temp_socket();
    let received = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&received);
    let daemon = fake_daemon(&socket, move |conn| {
        let line = conn.recv_line().unwrap().unwrap();
        sink.lock().unwrap().push(decode_command(&line));
    });
    let (link, events) = DaemonLink::start(config(socket, || {}));
    assert!(matches!(
        link.send(&Command::SyncNow),
        Err(LinkError::NotConnected) | Ok(())
    ));
    assert_eq!(events.recv_timeout(WAIT), Some(LinkEvent::Connected));
    link.send(&Command::SyncNow).unwrap();
    daemon.join().unwrap();
    assert_eq!(*received.lock().unwrap(), vec![Some(Command::SyncNow)]);
}

#[test]
fn sending_without_a_daemon_fails() {
    let (link, _events) = DaemonLink::start(config(temp_socket(), || {}));
    assert!(matches!(
        link.send(&Command::SyncNow),
        Err(LinkError::NotConnected)
    ));
}
