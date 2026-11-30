//! The IPC server: accepts app connections, forwards commands, broadcasts notices
//! (contracts/ipc.md).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use astro_core::ipc::{
    Command, LineReader, LineWriter, Notice, PROTOCOL_VERSION, SocketListener, decode_command,
};

use crate::scheduler::Msg;
use crate::sync::NoticeSink;

type Writer = Arc<Mutex<LineWriter>>;

/// The connected apps.
#[derive(Clone, Default)]
pub struct Clients {
    inner: Arc<Mutex<Vec<(u64, Writer)>>>,
    next_id: Arc<AtomicU64>,
}

impl Clients {
    fn add(&self, writer: LineWriter) -> (u64, Writer) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let writer = Arc::new(Mutex::new(writer));
        self.inner
            .lock()
            .expect("lock")
            .push((id, Arc::clone(&writer)));
        (id, writer)
    }

    fn remove(&self, id: u64) {
        self.inner.lock().expect("lock").retain(|(i, _)| *i != id);
    }

    /// Number of connected apps.
    pub fn len(&self) -> usize {
        self.inner.lock().expect("lock").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sends a notice to every app; apps that cannot be reached are dropped.
    pub fn broadcast(&self, notice: &Notice) {
        self.inner
            .lock()
            .expect("lock")
            .retain(|(_, writer)| writer.lock().expect("lock").send(notice).is_ok());
    }

    /// A notice sink for the sync engine.
    pub fn sink(&self) -> NoticeSink {
        let clients = self.clone();
        Arc::new(move |notice| clients.broadcast(&notice))
    }
}

/// Accepts connections until the listener fails. Each app gets a reader thread; when an app
/// goes away, the scheduler gets [`Msg::AppDisconnected`].
pub fn serve(listener: SocketListener, clients: Clients, scheduler: Sender<Msg>) {
    loop {
        let connection = match listener.accept() {
            Ok(connection) => connection,
            Err(e) => {
                eprintln!("astro-daemon: IPC accept failed: {e}");
                continue;
            }
        };
        let (reader, writer) = connection.split();
        let (id, writer) = clients.add(writer);
        let clients = clients.clone();
        let scheduler = scheduler.clone();
        std::thread::spawn(move || {
            read_commands(reader, &writer, &scheduler);
            clients.remove(id);
            // A closed scheduler means the daemon is stopping anyway.
            let _ = scheduler.send(Msg::AppDisconnected);
        });
    }
}

fn read_commands(mut reader: LineReader, writer: &Writer, scheduler: &Sender<Msg>) {
    while let Ok(Some(line)) = reader.recv_line() {
        let Some(command) = decode_command(&line) else {
            eprintln!(
                "astro-daemon: skipped unknown IPC message: {}",
                line.trim_end()
            );
            continue;
        };
        let msg = match command {
            Command::Hello { .. } => {
                let welcome = Notice::Welcome {
                    version: PROTOCOL_VERSION,
                };
                if writer.lock().expect("lock").send(&welcome).is_err() {
                    return;
                }
                continue;
            }
            Command::SyncNow => Msg::SyncNow,
            other => Msg::Command(other),
        };
        if scheduler.send(msg).is_err() {
            return;
        }
    }
}
