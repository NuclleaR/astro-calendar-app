//! App ↔ daemon protocol over a local socket (contracts/ipc.md, research R12).
//!
//! Messages are UTF-8 JSON, one per line, with a `type` field. Unknown types are skipped so the
//! app and the daemon can differ by one version.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Listener, ListenerOptions, Name, Stream,
};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::model::Provider;

/// Protocol version exchanged in `Hello` / `Welcome`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Which side wins a conflict (FR-033).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    Mine,
    Theirs,
}

/// Commands from the app to the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Command {
    Hello { version: u32 },
    SyncNow,
    ConnectAccount { provider: Provider },
    ReconnectAccount { account_id: i64 },
    DisconnectAccount { account_id: i64 },
    ChangesQueued,
    ResolveConflict { pending_change_id: i64, keep: Keep },
    FetchRange { start: Date, end: Date },
    SettingsChanged,
}

/// Why connecting an account failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountErrorReason {
    Cancelled,
    ConsentRequired,
    MissingScopes,
    Network,
    NotConfigured,
    Other,
}

/// Events from the daemon to the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Notice {
    Welcome {
        version: u32,
    },
    SyncStarted {
        account_id: i64,
    },
    SyncFinished {
        account_id: i64,
        ok: bool,
        error: Option<String>,
    },
    DataChanged,
    AccountConnected {
        account_id: i64,
    },
    AccountError {
        provider: Option<Provider>,
        account_id: Option<i64>,
        reason: AccountErrorReason,
        detail: String,
    },
    AccountRemoved {
        account_id: i64,
    },
    RangeReady {
        start: Date,
        end: Date,
    },
    RangeUnavailable {
        start: Date,
        end: Date,
        reason: String,
    },
    /// Tray "Open calendar" while the app runs: bring the window to the front (FR-044).
    ShowWindow,
    /// Tray "Quit": close the window and exit; the daemon exits next (FR-044).
    Quit,
}

/// One message as a JSON line ending in `\n`.
pub fn encode<T: Serialize>(message: &T) -> String {
    let mut line = serde_json::to_string(message).expect("IPC messages always serialise");
    line.push('\n');
    line
}

/// Parses a command line; unknown types and malformed lines give `None`.
pub fn decode_command(line: &str) -> Option<Command> {
    serde_json::from_str(line.trim_end()).ok()
}

/// Parses a notice line; unknown types and malformed lines give `None`.
pub fn decode_notice(line: &str) -> Option<Notice> {
    serde_json::from_str(line.trim_end()).ok()
}

/// Where the daemon listens: a socket file on Unix, a named pipe on Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketName {
    File(PathBuf),
    Namespaced(String),
}

impl SocketName {
    fn to_name(&self) -> io::Result<Name<'_>> {
        match self {
            SocketName::File(path) => path.as_path().to_fs_name::<GenericFilePath>(),
            SocketName::Namespaced(name) => name.as_str().to_ns_name::<GenericNamespaced>(),
        }
    }
}

/// The per-user socket name. On Unix the file lives in the user's data directory.
pub fn socket_name(data_dir: &Path) -> io::Result<SocketName> {
    if cfg!(windows) {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_owned());
        Ok(SocketName::Namespaced(format!("astro-calendar-{user}")))
    } else {
        std::fs::create_dir_all(data_dir)?;
        Ok(SocketName::File(data_dir.join("daemon.sock")))
    }
}

/// A listening socket in the daemon.
pub struct SocketListener {
    inner: Listener,
}

impl SocketListener {
    /// Waits for the next app connection.
    pub fn accept(&self) -> io::Result<Connection> {
        Ok(Connection::new(self.inner.accept()?))
    }
}

/// Starts listening. A stale socket file is replaced; the daemon's lock file guarantees that
/// only one daemon runs.
pub fn listen(name: &SocketName) -> io::Result<SocketListener> {
    let inner = ListenerOptions::new()
        .name(name.to_name()?)
        .try_overwrite(true)
        .create_sync()?;
    Ok(SocketListener { inner })
}

/// Connects to a listening daemon.
pub fn connect(name: &SocketName) -> io::Result<Connection> {
    Ok(Connection::new(Stream::connect(name.to_name()?)?))
}

/// A line-based connection.
pub struct Connection {
    reader: LineReader,
    writer: LineWriter,
}

/// `&Stream` implements `Read` and `Write`, so both halves share one stream.
struct Shared(Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

impl Connection {
    fn new(stream: Stream) -> Connection {
        let stream = Arc::new(stream);
        Connection {
            reader: LineReader {
                inner: BufReader::new(Shared(Arc::clone(&stream))),
            },
            writer: LineWriter {
                inner: Shared(stream),
            },
        }
    }

    pub fn send<T: Serialize>(&mut self, message: &T) -> io::Result<()> {
        self.writer.send(message)
    }

    /// The next line, or `None` when the peer closed the connection.
    pub fn recv_line(&mut self) -> io::Result<Option<String>> {
        self.reader.recv_line()
    }

    /// Splits into halves so one thread can read while others write.
    pub fn split(self) -> (LineReader, LineWriter) {
        (self.reader, self.writer)
    }
}

/// The reading half of a connection.
pub struct LineReader {
    inner: BufReader<Shared>,
}

impl LineReader {
    pub fn recv_line(&mut self) -> io::Result<Option<String>> {
        let mut line = String::new();
        if self.inner.read_line(&mut line)? == 0 {
            Ok(None)
        } else {
            Ok(Some(line))
        }
    }
}

/// The writing half of a connection.
pub struct LineWriter {
    inner: Shared,
}

impl LineWriter {
    pub fn send<T: Serialize>(&mut self, message: &T) -> io::Result<()> {
        self.inner.write_all(encode(message).as_bytes())?;
        self.inner.flush()
    }
}
