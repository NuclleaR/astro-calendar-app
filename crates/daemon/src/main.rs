//! astro-daemon: single instance, IPC server and scheduler loop (plan.md, research R3, R12).

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};

use astro_core::ipc::{Command, Keep, Notice, listen, socket_name};
use astro_core::model::Provider as ProviderKind;
use astro_core::paths;
use astro_core::store::Store;
use astro_daemon::accounts::Accounts;
use astro_daemon::config;
use astro_daemon::http::Http;
use astro_daemon::lifecycle::{AppStarter, Lifecycle, Next, app_path};
use astro_daemon::provider::google::GoogleCalendar;
use astro_daemon::provider::msgraph::MsGraph;
use astro_daemon::reminders::{DesktopNotifier, Reminders};
#[cfg(target_os = "linux")]
use astro_daemon::scheduler;
use astro_daemon::scheduler::{InstanceLock, Job, Jobs, Msg, Schedule};
use astro_daemon::secrets::{OsSecretStore, SecretStore};
use astro_daemon::server::{Clients, serve};
use astro_daemon::sync::Engine;
use astro_daemon::tokens::OAuthTokens;
#[cfg(target_os = "linux")]
use astro_daemon::tray::{self, Bus, Tray};
use jiff::Timestamp;
use jiff::tz::TimeZone;

type BoxError = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("astro-daemon: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Everything command handlers need.
struct Daemon {
    engine: Arc<Engine>,
    accounts: Arc<Accounts>,
    tokens: Arc<OAuthTokens>,
    clients: Clients,
    scheduler: Sender<Msg>,
    /// Syncs and sends run one at a time in the background.
    jobs: Arc<Jobs>,
    db_path: std::path::PathBuf,
    #[cfg(target_os = "linux")]
    tray: Option<Tray>,
}

/// The tray icon with its menu in the UI language; `None` without a session bus (research R17).
#[cfg(target_os = "linux")]
fn start_tray(store: &Store, scheduler: Sender<Msg>) -> Option<Tray> {
    let labels = tray::menu_labels(ui_language(store));
    let started = Tray::start(Bus::Session, labels, move |action| {
        // A closed scheduler means the daemon is stopping anyway.
        let _ = scheduler.send(Msg::Tray(action));
    });
    match started {
        Ok(tray) => Some(tray),
        Err(e) => {
            eprintln!("astro-daemon: no tray icon: {e}");
            None
        }
    }
}

/// The language setting, else the system language (FR-040).
#[cfg(target_os = "linux")]
fn ui_language(store: &Store) -> astro_core::model::Language {
    store
        .language()
        .ok()
        .flatten()
        .unwrap_or_else(tray::system_language)
}

fn run() -> Result<(), BoxError> {
    let data_dir = paths::data_dir().ok_or("cannot find the user data directory")?;
    let Some(_lock) = InstanceLock::acquire(&paths::lock_path(&data_dir))? else {
        eprintln!("astro-daemon: another instance is running");
        return Ok(());
    };
    let db_path = paths::database_path(&data_dir);
    let store = Store::open(&db_path)?;
    // No sync runs yet; a crash may have left one marked as running (FR-027).
    store.reset_sync_in_progress()?;
    #[cfg(target_os = "linux")]
    install_autostart();
    let reminders = Reminders::new(Arc::new(DesktopNotifier), TimeZone::system());

    let http = Http::new();
    let clients = Clients::default();
    let secrets: Arc<dyn SecretStore> = Arc::new(OsSecretStore::new());
    let tokens = Arc::new(OAuthTokens::new(
        http.clone(),
        Arc::clone(&secrets),
        Arc::new(config::auth_for),
        Arc::new(Timestamp::now),
    ));
    let mut engine = Engine::new(db_path.clone(), tokens.clone(), clients.sink());
    if config::microsoft_client_id().is_some() {
        engine = engine.with_provider(
            ProviderKind::Microsoft,
            Arc::new(MsGraph::new(http.clone())),
        );
    }
    if config::google_client_id().is_some() {
        engine = engine.with_provider(
            ProviderKind::Google,
            Arc::new(GoogleCalendar::new(http.clone())),
        );
    }
    let accounts = Accounts::new(
        db_path.clone(),
        http,
        Arc::clone(&secrets),
        Arc::new(config::auth_for),
    );

    let (tx, rx) = mpsc::channel();
    // The tray first, so the lifetime rules know about it before the first app connects.
    #[cfg(target_os = "linux")]
    let tray = start_tray(&store, tx.clone());
    #[cfg(target_os = "linux")]
    let tray_shown = {
        let flag = tray.as_ref().map(Tray::shown_flag);
        move || {
            flag.as_ref()
                .is_some_and(|shown| shown.load(std::sync::atomic::Ordering::SeqCst))
        }
    };
    #[cfg(not(target_os = "linux"))]
    let tray_shown = || false;
    let mut lifecycle = Lifecycle::new(
        clients.clone(),
        tray_shown,
        AppStarter::new(app_path(&std::env::current_exe()?)),
    );

    // Missed reminders right at resume, not at the next scheduled wake (research R11).
    #[cfg(target_os = "linux")]
    {
        let resumed = tx.clone();
        if let Err(e) = scheduler::watch_resume(None, move || {
            let _ = resumed.send(Msg::Resumed);
        }) {
            eprintln!("astro-daemon: cannot watch for resume from suspend: {e}");
        }
    }

    let listener = listen(&socket_name(&data_dir)?)?;
    let server_clients = clients.clone();
    let server_tx = tx.clone();
    std::thread::spawn(move || serve(listener, server_clients, server_tx));
    eprintln!("astro-daemon: started");

    let daemon = Daemon {
        engine: Arc::new(engine),
        accounts: Arc::new(accounts),
        tokens,
        clients,
        scheduler: tx,
        jobs: Arc::new(Jobs::default()),
        db_path,
        #[cfg(target_os = "linux")]
        tray,
    };
    let mut schedule = Schedule::from_store(&store, Timestamp::now())?;
    run_job(&daemon, Job::Sync);
    // FR-036: reminders missed while the daemon was not running, at once.
    let mut next_reminder = scan_reminders(&reminders, &store);
    loop {
        let wait = schedule.wait(Timestamp::now(), next_reminder);
        match rx.recv_timeout(wait) {
            // Window opened, Sync button, new account; after a resume the data is stale too.
            Ok(Msg::SyncNow | Msg::Resumed) => {
                run_job(&daemon, Job::Sync);
                schedule.synced(Timestamp::now());
            }
            Err(RecvTimeoutError::Timeout) => {
                if schedule.sync_due(Timestamp::now()) {
                    run_job(&daemon, Job::Sync);
                    schedule.synced(Timestamp::now());
                }
            }
            // A sync or a send changed events: their reminders are looked at below.
            Ok(Msg::DataChanged) => {}
            Ok(Msg::Command(command)) => {
                if command == Command::SettingsChanged {
                    // FR-023: the new interval applies to the following syncs.
                    schedule.set_interval(store.sync_interval_minutes()?);
                }
                handle_command(command, &daemon);
            }
            Ok(Msg::AppDisconnected) => {
                if lifecycle.app_disconnected() == Next::Stop {
                    eprintln!("astro-daemon: the last app closed and there is no tray; stopping");
                    return Ok(());
                }
            }
            Ok(Msg::Tray(action)) => {
                if lifecycle.tray_action(action) == Next::Stop {
                    eprintln!("astro-daemon: quit from the tray");
                    return Ok(());
                }
            }
            Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        // Every wake shows what came due (FR-029, FR-036) and finds the next reminder.
        next_reminder = scan_reminders(&reminders, &store);
    }
}

/// FR-022: start at login. Written once; the user's own changes to the file are kept.
#[cfg(target_os = "linux")]
fn install_autostart() {
    let (Some(file), Ok(exe)) = (
        astro_daemon::autostart::user_desktop_file(),
        std::env::current_exe(),
    ) else {
        return;
    };
    match astro_daemon::autostart::ensure(&file, &exe) {
        Ok(true) => eprintln!("astro-daemon: added {} to autostart", exe.display()),
        Ok(false) => {}
        Err(e) => eprintln!("astro-daemon: cannot write {}: {e}", file.display()),
    }
}

/// Shows due reminders; returns the next one. Errors are logged, the daemon keeps running.
fn scan_reminders(reminders: &Reminders, store: &Store) -> Option<Timestamp> {
    match reminders.scan(store, Timestamp::now()) {
        Ok(next) => next,
        Err(e) => {
            eprintln!("astro-daemon: cannot look for reminders: {e}");
            None
        }
    }
}

/// Runs a sync or a send in the background. A request while one runs is folded into one more
/// run, so a change is never sent twice at the same time.
fn run_job(daemon: &Daemon, job: Job) {
    if !daemon.jobs.request(job) {
        return;
    }
    let engine = Arc::clone(&daemon.engine);
    let jobs = Arc::clone(&daemon.jobs);
    let scheduler = daemon.scheduler.clone();
    std::thread::spawn(move || {
        while let Some(job) = jobs.next() {
            match job {
                Job::Sync => {
                    for (account_id, result) in engine.sync_all() {
                        if let Err(e) = result {
                            eprintln!("astro-daemon: sync of account {account_id} failed: {e}");
                        }
                    }
                }
                Job::Push => {
                    for (account_id, result) in engine.push_all() {
                        match result {
                            // A new series or a split brings occurrences: pull them now.
                            Ok(accepted) if accepted > 0 => {
                                if let Err(e) = engine.sync_account(account_id) {
                                    eprintln!(
                                        "astro-daemon: sync of account {account_id} failed: {e}"
                                    );
                                }
                            }
                            Ok(_) => {}
                            Err(e) => eprintln!(
                                "astro-daemon: sending changes of account {account_id} failed: {e}"
                            ),
                        }
                    }
                }
            }
            // New or changed events may bring reminders; a closed scheduler means stopping.
            let _ = scheduler.send(Msg::DataChanged);
        }
    });
}

/// Runs the browser sign-in on its own thread; the result goes to every app.
fn connect(daemon: &Daemon, provider: ProviderKind, existing: Option<i64>) {
    let accounts = Arc::clone(&daemon.accounts);
    let clients = daemon.clients.clone();
    let scheduler = daemon.scheduler.clone();
    std::thread::spawn(move || {
        match accounts.connect(provider, |url| open::that_detached(url)) {
            Ok(account_id) => {
                clients.broadcast(&Notice::AccountConnected { account_id });
                // A closed scheduler means the daemon is stopping; nothing to do then.
                let _ = scheduler.send(Msg::SyncNow);
            }
            Err(error) => clients.broadcast(&Notice::AccountError {
                provider: Some(provider),
                account_id: existing,
                reason: error.reason,
                detail: error.detail,
            }),
        }
    });
}

fn handle_command(command: Command, daemon: &Daemon) {
    match command {
        // The loop re-reads the interval before every wait; the tray menu follows the language.
        Command::SettingsChanged => {
            #[cfg(target_os = "linux")]
            if let (Some(tray), Ok(store)) = (&daemon.tray, Store::open(&daemon.db_path)) {
                tray.set_labels(tray::menu_labels(ui_language(&store)));
            }
        }
        Command::ConnectAccount { provider } => connect(daemon, provider, None),
        Command::ReconnectAccount { account_id } => {
            let provider = Store::open(&daemon.db_path)
                .ok()
                .and_then(|store| store.account(account_id).ok().flatten())
                .map(|account| account.provider);
            match provider {
                Some(provider) => {
                    daemon.tokens.forget(account_id);
                    connect(daemon, provider, Some(account_id));
                }
                None => eprintln!("astro-daemon: reconnect of unknown account {account_id}"),
            }
        }
        // FR-018: the app queued changes; send them now.
        Command::ChangesQueued => run_job(daemon, Job::Push),
        // FR-033: the store change is local; "keep mine" is sent by the send job.
        Command::ResolveConflict {
            pending_change_id,
            keep,
        } => {
            let resolved = Store::open(&daemon.db_path)
                .map_err(|e| e.to_string())
                .and_then(|store| {
                    match keep {
                        Keep::Mine => store.keep_mine(pending_change_id),
                        Keep::Theirs => store.keep_theirs(pending_change_id),
                    }
                    .map_err(|e| e.to_string())
                });
            match resolved {
                Ok(()) => {
                    daemon.clients.broadcast(&Notice::DataChanged);
                    run_job(daemon, Job::Push);
                }
                Err(e) => {
                    eprintln!("astro-daemon: cannot resolve conflict {pending_change_id}: {e}")
                }
            }
        }
        Command::FetchRange { start, end } => {
            let engine = Arc::clone(&daemon.engine);
            std::thread::spawn(move || engine.fetch_range(start, end));
        }
        Command::DisconnectAccount { account_id } => {
            daemon.tokens.forget(account_id);
            if let Err(error) = daemon
                .accounts
                .disconnect(account_id, &daemon.clients.sink())
            {
                eprintln!("astro-daemon: disconnect of account {account_id} failed: {error:?}");
                daemon.clients.broadcast(&Notice::AccountError {
                    provider: None,
                    account_id: Some(account_id),
                    reason: error.reason,
                    detail: error.detail,
                });
            }
        }
        other => eprintln!("astro-daemon: command not handled yet: {other:?}"),
    }
}
