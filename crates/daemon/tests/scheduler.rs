//! T018: scheduler timing, SyncNow wake-up, folding, single instance.

use std::sync::mpsc;
use std::time::Duration;

use astro_daemon::scheduler::{InstanceLock, Job, Jobs, Msg, Schedule, SyncGate, wait_duration};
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

// T066: sync and send share one worker, so a change is never sent twice at the same time.

#[test]
fn the_first_request_starts_the_worker_and_later_ones_are_folded_in() {
    let jobs = Jobs::default();
    assert!(jobs.request(Job::Push), "nothing runs: start a worker");
    assert!(!jobs.request(Job::Sync), "a worker runs: it picks this up");
    assert!(!jobs.request(Job::Push));
    // The worker runs a sync first (it pulls and sends), then the send once more.
    assert_eq!(jobs.next(), Some(Job::Sync));
    assert_eq!(jobs.next(), Some(Job::Push));
    assert_eq!(jobs.next(), None);
    assert!(
        jobs.request(Job::Sync),
        "the worker stopped: start a new one"
    );
}

#[test]
fn a_request_while_the_worker_stops_is_not_lost() {
    let jobs = std::sync::Arc::new(Jobs::default());
    for _ in 0..200 {
        assert!(jobs.request(Job::Push));
        assert_eq!(jobs.next(), Some(Job::Push));
        let other = std::sync::Arc::clone(&jobs);
        let requester = std::thread::spawn(move || other.request(Job::Push));
        let mut ran = 0;
        while jobs.next().is_some() {
            ran += 1;
        }
        let started_new = requester.join().unwrap();
        // Either this worker ran the request, or the requester started a new worker.
        assert!(ran == 1 || started_new, "the request was dropped");
        if started_new {
            while jobs.next().is_some() {}
        }
    }
}

// T075: the interval from the settings and the reminder wake-up (FR-023, FR-028).

#[test]
fn the_interval_comes_from_the_settings() {
    let dir = std::env::temp_dir().join(format!(
        "astro-sched-{}-{}",
        std::process::id(),
        Timestamp::now().as_nanosecond()
    ));
    let store = astro_core::store::Store::open(&dir.join("astro.db")).unwrap();
    let schedule = Schedule::from_store(&store, ts(0)).unwrap();
    assert_eq!(schedule.next_sync(), ts(15 * 60), "15 minutes by default");

    store.set_sync_interval_minutes(30).unwrap();
    let schedule = Schedule::from_store(&store, ts(0)).unwrap();
    assert_eq!(schedule.next_sync(), ts(30 * 60));
}

#[test]
fn a_new_interval_applies_to_the_following_syncs() {
    let mut schedule = Schedule::new(ts(0), 15);
    schedule.set_interval(5);
    assert_eq!(
        schedule.next_sync(),
        ts(5 * 60),
        "counted from the last sync"
    );
    schedule.synced(ts(5 * 60));
    assert_eq!(schedule.next_sync(), ts(10 * 60));
    schedule.set_interval(0);
    assert_eq!(
        schedule.next_sync(),
        ts(10 * 60),
        "a non-positive interval is ignored"
    );
}

#[test]
fn the_next_reminder_shortens_the_wait() {
    let schedule = Schedule::new(ts(0), 15);
    assert_eq!(schedule.wait(ts(60), None), Duration::from_secs(14 * 60));
    assert_eq!(
        schedule.wait(ts(60), Some(ts(120))),
        Duration::from_secs(60)
    );
    assert!(!schedule.sync_due(ts(60)));
    assert!(schedule.sync_due(ts(15 * 60)));
}
