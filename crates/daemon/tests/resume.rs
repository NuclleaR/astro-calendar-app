//! T079: missed reminders right after resume: logind `PrepareForSleep(false)` (research R11).
//!
//! The test starts its own `dbus-daemon` in place of the system bus; it is skipped when
//! `dbus-daemon` is not installed.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use astro_daemon::scheduler::watch_resume;
use dbus::blocking::Connection;
use dbus::channel::Sender;
use dbus::message::Message;

struct PrivateBus {
    child: Child,
    address: String,
}

impl PrivateBus {
    fn start() -> Option<PrivateBus> {
        let mut child = match std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
        {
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

fn prepare_for_sleep(conn: &Connection, sleeping: bool) {
    let signal = Message::new_signal(
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
        "PrepareForSleep",
    )
    .unwrap()
    .append1(sleeping);
    conn.send(signal).unwrap();
}

#[test]
fn waking_up_calls_back_once_and_going_to_sleep_does_not() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let _watcher = watch_resume(Some(&bus.address), move || {
        let _ = tx.send(());
    })
    .unwrap();

    let logind = Connection::new_address(&bus.address).unwrap();
    logind
        .request_name("org.freedesktop.login1", false, true, true)
        .unwrap();
    // The watcher's match rule must be in place before the signals go out.
    std::thread::sleep(Duration::from_millis(200));
    prepare_for_sleep(&logind, true);
    prepare_for_sleep(&logind, false);

    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "only the wake-up counts"
    );
}
