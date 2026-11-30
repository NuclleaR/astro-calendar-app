//! The daemon's IPC server: handshake, commands to the scheduler, broadcast (T019, contracts/ipc.md).

mod support;

use std::sync::mpsc;
use std::time::Duration;

use astro_core::ipc::{
    Command, Notice, PROTOCOL_VERSION, connect, decode_notice, listen, socket_name,
};
use astro_core::model::Provider;
use astro_daemon::scheduler::Msg;
use astro_daemon::server::{Clients, serve};

fn start() -> (astro_core::ipc::SocketName, Clients, mpsc::Receiver<Msg>) {
    let dir = support::temp_dir();
    let name = socket_name(&dir).unwrap();
    let listener = listen(&name).unwrap();
    let clients = Clients::default();
    let (tx, rx) = mpsc::channel();
    let server_clients = clients.clone();
    std::thread::spawn(move || serve(listener, server_clients, tx));
    (name, clients, rx)
}

#[test]
fn hello_gets_welcome() {
    let (name, _clients, _rx) = start();
    let mut conn = connect(&name).unwrap();
    conn.send(&Command::Hello {
        version: PROTOCOL_VERSION,
    })
    .unwrap();
    let line = conn.recv_line().unwrap().unwrap();
    assert_eq!(
        decode_notice(&line),
        Some(Notice::Welcome {
            version: PROTOCOL_VERSION
        })
    );
}

#[test]
fn commands_reach_the_scheduler() {
    let (name, _clients, rx) = start();
    let mut conn = connect(&name).unwrap();
    conn.send(&Command::SyncNow).unwrap();
    conn.send(&Command::ConnectAccount {
        provider: Provider::Google,
    })
    .unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        Msg::SyncNow
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        Msg::Command(Command::ConnectAccount {
            provider: Provider::Google
        })
    );
}

#[test]
fn notices_are_broadcast_to_every_connected_app() {
    let (name, clients, _rx) = start();
    let mut a = connect(&name).unwrap();
    let mut b = connect(&name).unwrap();
    // The handshake makes sure both connections are registered.
    for conn in [&mut a, &mut b] {
        conn.send(&Command::Hello {
            version: PROTOCOL_VERSION,
        })
        .unwrap();
        conn.recv_line().unwrap().unwrap();
    }
    clients.broadcast(&Notice::DataChanged);
    for conn in [&mut a, &mut b] {
        let line = conn.recv_line().unwrap().unwrap();
        assert_eq!(decode_notice(&line), Some(Notice::DataChanged));
    }
}

#[test]
fn disconnected_apps_are_dropped() {
    let (name, clients, _rx) = start();
    let mut conn = connect(&name).unwrap();
    conn.send(&Command::Hello {
        version: PROTOCOL_VERSION,
    })
    .unwrap();
    conn.recv_line().unwrap().unwrap();
    assert_eq!(clients.len(), 1);
    drop(conn);
    std::thread::sleep(Duration::from_millis(200));
    clients.broadcast(&Notice::DataChanged);
    assert_eq!(clients.len(), 0);
}
