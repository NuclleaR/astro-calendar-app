//! T016: IPC message round-trip and local-socket exchange (contracts/ipc.md).

mod common;

use astro_core::ipc::{
    AccountErrorReason, Command, Keep, Notice, PROTOCOL_VERSION, connect, decode_command,
    decode_notice, encode, listen, socket_name,
};
use astro_core::model::Provider;
use jiff::civil::date;

fn all_commands() -> Vec<Command> {
    vec![
        Command::Hello {
            version: PROTOCOL_VERSION,
        },
        Command::SyncNow,
        Command::ConnectAccount {
            provider: Provider::Google,
        },
        Command::ReconnectAccount { account_id: 7 },
        Command::DisconnectAccount { account_id: 7 },
        Command::ChangesQueued,
        Command::ResolveConflict {
            pending_change_id: 3,
            keep: Keep::Mine,
        },
        Command::ResolveConflict {
            pending_change_id: 3,
            keep: Keep::Theirs,
        },
        Command::FetchRange {
            start: date(2027, 6, 1),
            end: date(2027, 7, 1),
        },
        Command::SettingsChanged,
    ]
}

fn all_notices() -> Vec<Notice> {
    vec![
        Notice::Welcome {
            version: PROTOCOL_VERSION,
        },
        Notice::SyncStarted { account_id: 1 },
        Notice::SyncFinished {
            account_id: 1,
            ok: false,
            error: Some("offline".to_owned()),
        },
        Notice::DataChanged,
        Notice::AccountConnected { account_id: 1 },
        Notice::AccountError {
            provider: Some(Provider::Microsoft),
            account_id: None,
            reason: AccountErrorReason::ConsentRequired,
            detail: "admin approval required".to_owned(),
        },
        Notice::AccountRemoved { account_id: 1 },
        Notice::RangeReady {
            start: date(2027, 6, 1),
            end: date(2027, 7, 1),
        },
        Notice::RangeUnavailable {
            start: date(2027, 6, 1),
            end: date(2027, 7, 1),
            reason: "offline".to_owned(),
        },
        Notice::ShowWindow,
        Notice::Quit,
    ]
}

#[test]
fn every_command_round_trips_as_one_json_line() {
    for command in all_commands() {
        let line = encode(&command);
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(decode_command(&line), Some(command));
    }
}

#[test]
fn every_notice_round_trips_as_one_json_line() {
    for notice in all_notices() {
        let line = encode(&notice);
        assert_eq!(decode_notice(&line), Some(notice));
    }
}

#[test]
fn wire_format_uses_a_type_field() {
    assert_eq!(encode(&Command::SyncNow), "{\"type\":\"SyncNow\"}\n");
    let line = encode(&Command::ConnectAccount {
        provider: Provider::Microsoft,
    });
    assert_eq!(
        line,
        "{\"type\":\"ConnectAccount\",\"provider\":\"microsoft\"}\n"
    );
    // The tray notices (contracts/ipc.md, FR-044).
    assert_eq!(encode(&Notice::ShowWindow), "{\"type\":\"ShowWindow\"}\n");
    assert_eq!(encode(&Notice::Quit), "{\"type\":\"Quit\"}\n");
}

#[test]
fn unknown_or_malformed_lines_are_skipped() {
    assert_eq!(decode_command("{\"type\":\"FutureThing\",\"x\":1}"), None);
    assert_eq!(decode_notice("{\"type\":\"FutureNotice\"}"), None);
    assert_eq!(decode_command("not json"), None);
}

#[test]
fn local_socket_exchanges_hello_and_welcome() {
    let dir = common::temp_db_path().parent().unwrap().to_path_buf();
    let name = socket_name(&dir).unwrap();
    let listener = listen(&name).unwrap();

    let server = std::thread::spawn(move || {
        let mut conn = listener.accept().unwrap();
        let line = conn.recv_line().unwrap().unwrap();
        assert_eq!(
            decode_command(&line),
            Some(Command::Hello {
                version: PROTOCOL_VERSION
            })
        );
        conn.send(&Notice::Welcome {
            version: PROTOCOL_VERSION,
        })
        .unwrap();
    });

    let mut client = connect(&socket_name(&dir).unwrap()).unwrap();
    client
        .send(&Command::Hello {
            version: PROTOCOL_VERSION,
        })
        .unwrap();
    let reply = client.recv_line().unwrap().unwrap();
    assert_eq!(
        decode_notice(&reply),
        Some(Notice::Welcome {
            version: PROTOCOL_VERSION
        })
    );
    server.join().unwrap();
}
