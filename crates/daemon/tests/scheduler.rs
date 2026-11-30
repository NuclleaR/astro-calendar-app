//! T018: scheduler timing, SyncNow wake-up, folding, single instance.

use std::sync::mpsc;
use std::time::Duration;

use astro_daemon::scheduler::{InstanceLock, Msg, SyncGate, wait_duration};
use jiff::{Timestamp, ToSpan};

fn ts(seconds: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + seconds).unwrap()
}

#[test]
fn wait_is_the_earlier_of_next_sync_and_next_reminder() {
    let now = ts(0);
    assert_eq!(wait_duration(now, ts(900), None), Duration::from_secs(900));
    assert_eq!(
        wait_duration(now, ts(900), Some(ts(60))),
        Duration::from_secs(60)
    );
    assert_eq!(
        wait_duration(now, ts(30), Some(ts(60))),
        Duration::from_secs(30)
    );
}

#[test]
fn past_deadlines_give_zero_wait() {
    let now = ts(100);
    assert_eq!(wait_duration(now, ts(50), None), Duration::ZERO);
    assert_eq!(
        wait_duration(now, ts(900), Some(now - 10.seconds())),
        Duration::ZERO
    );
}

#[test]
fn sync_now_wakes_the_loop_at_once() {
    let (tx, rx) = mpsc::channel();
    let waiter = std::thread::spawn(move || rx.recv_timeout(Duration::from_secs(600)));
    tx.send(Msg::SyncNow).unwrap();
    let got = waiter.join().unwrap();
    assert!(matches!(got, Ok(Msg::SyncNow)));
}

#[test]
fn a_second_sync_request_during_a_sync_is_folded_in() {
    let gate = SyncGate::default();
    let first = gate.try_begin();
    assert!(first.is_some());
    assert!(gate.try_begin().is_none(), "second sync must not start");
    drop(first);
    assert!(
        gate.try_begin().is_some(),
        "a new sync may start after the first ends"
    );
}

#[test]
fn a_second_daemon_instance_cannot_take_the_lock() {
    let dir = std::env::temp_dir().join(format!(
        "astro-lock-{}-{}",
        std::process::id(),
        Timestamp::now().as_nanosecond()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("daemon.lock");
    let first = InstanceLock::acquire(&path).unwrap();
    assert!(first.is_some());
    let second = InstanceLock::acquire(&path).unwrap();
    assert!(second.is_none());
    drop(first);
    assert!(InstanceLock::acquire(&path).unwrap().is_some());
}
