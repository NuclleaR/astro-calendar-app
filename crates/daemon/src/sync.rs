//! The sync engine: pull provider changes into the store (research R7, R8).
//!
//! One worker thread per account; requests inside an account run one after another.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use astro_core::ipc::{Keep, Notice};
use astro_core::model::{
    Account, AccountStatus, Calendar, ChangeOp, ChangeState, PendingChange,
    Provider as ProviderKind,
};
use astro_core::store::{Store, StoreError};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::conflicts::{self, Check};
use crate::provider::{Provider, ProviderError, RemoteEvent, Target, Window, Write};

/// Hands out access tokens for accounts (refreshing them when needed).
pub trait TokenSource: Send + Sync {
    fn access_token(&self, account: &Account) -> Result<String, ProviderError>;
}

/// Where the engine sends notices for connected apps.
pub type NoticeSink = Arc<dyn Fn(Notice) + Send + Sync>;
/// The engine's clock (injected in tests).
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// How sending one change ended.
enum Outcome {
    Sent(Result<Option<RemoteEvent>, ProviderError>),
    Conflict(Option<RemoteEvent>),
}

/// The etag a write is based on (`If-Match`).
fn set_etag(write: &mut Write, etag: Option<String>) {
    match write {
        Write::Update { target, .. }
        | Write::Delete { target, .. }
        | Write::Respond { target, .. } => target.etag = etag,
        Write::Create { .. } => {}
    }
}

/// Marks the account's own attendee entry: Graph does not flag it (FR-021).
pub fn mark_self(mut remote: RemoteEvent, account_email: &str) -> RemoteEvent {
    for attendee in &mut remote.attendees {
        if attendee.email.eq_ignore_ascii_case(account_email) {
            attendee.is_self = true;
        }
    }
    remote
}

/// The window for a given local day: today − 3 months to today + 3 months (FR-030).
pub fn window_for(today: Date) -> Window {
    let (start, end) = astro_core::model::cache_window(today);
    Window { start, end }
}

fn store_error(e: StoreError) -> ProviderError {
    ProviderError::Other(format!("local store: {e}"))
}

/// Pulls changes from the providers into the store.
pub struct Engine {
    db_path: PathBuf,
    providers: HashMap<ProviderKind, Arc<dyn Provider>>,
    tokens: Arc<dyn TokenSource>,
    notify: NoticeSink,
    clock: Clock,
    tz: TimeZone,
}

impl Engine {
    pub fn new(db_path: PathBuf, tokens: Arc<dyn TokenSource>, notify: NoticeSink) -> Engine {
        Engine {
            db_path,
            providers: HashMap::new(),
            tokens,
            notify,
            clock: Arc::new(Timestamp::now),
            tz: TimeZone::system(),
        }
    }

    pub fn with_provider(mut self, kind: ProviderKind, provider: Arc<dyn Provider>) -> Engine {
        self.providers.insert(kind, provider);
        self
    }

    pub fn with_clock(mut self, clock: Clock, tz: TimeZone) -> Engine {
        self.clock = clock;
        self.tz = tz;
        self
    }

    pub fn db_path(&self) -> &std::path::Path {
        &self.db_path
    }

    pub fn provider(&self, kind: ProviderKind) -> Option<&Arc<dyn Provider>> {
        self.providers.get(&kind)
    }

    pub fn tokens(&self) -> &Arc<dyn TokenSource> {
        &self.tokens
    }

    pub fn notify(&self, notice: Notice) {
        (self.notify)(notice);
    }

    pub fn now(&self) -> Timestamp {
        (self.clock)()
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    /// The current window in the engine's time zone.
    pub fn window(&self) -> Window {
        window_for(self.tz.to_datetime(self.now()).date())
    }

    fn open(&self) -> Result<Store, ProviderError> {
        Store::open(&self.db_path).map_err(store_error)
    }

    /// Syncs every account, one thread per account.
    pub fn sync_all(&self) -> Vec<(i64, Result<(), ProviderError>)> {
        let accounts = match self.open().and_then(|s| s.accounts().map_err(store_error)) {
            Ok(accounts) => accounts,
            Err(e) => return vec![(0, Err(e))],
        };
        std::thread::scope(|scope| {
            let handles: Vec<_> = accounts
                .iter()
                .map(|account| {
                    let id = account.id;
                    scope.spawn(move || (id, self.sync_account(id)))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or((0, Err(ProviderError::Other("sync thread panicked".into()))))
                })
                .collect()
        })
    }

    /// Syncs one account and updates its SyncState (FR-027).
    pub fn sync_account(&self, account_id: i64) -> Result<(), ProviderError> {
        let store = self.open()?;
        let account = store
            .account(account_id)
            .map_err(store_error)?
            .ok_or_else(|| ProviderError::Other(format!("account {account_id} not found")))?;
        store
            .mark_sync_started(account_id, self.now())
            .map_err(store_error)?;
        self.notify(Notice::SyncStarted { account_id });

        // Pull first, then send what the app queued (FR-018, FR-031).
        let result = self
            .pull(&store, &account)
            .and_then(|()| self.push(&store, &account).map(|_| ()));

        let finished = self.now();
        let outcome = match &result {
            Ok(()) => store.mark_sync_finished(account_id, finished, Ok(())),
            Err(e) => store.mark_sync_finished(account_id, finished, Err(&e.to_string())),
        };
        outcome.map_err(store_error)?;
        self.notify(Notice::DataChanged);
        self.notify(Notice::SyncFinished {
            account_id,
            ok: result.is_ok(),
            error: result.as_ref().err().map(ToString::to_string),
        });
        result
    }

    /// Loads events of `[start, end)` from every visible calendar (FR-030). The next daily
    /// window slide prunes them again.
    pub fn fetch_range(&self, start: Date, end: Date) {
        let result = self.fetch_range_inner(start, end);
        self.notify(Notice::DataChanged);
        self.notify(match result {
            Ok(()) => Notice::RangeReady { start, end },
            Err(e) => Notice::RangeUnavailable {
                start,
                end,
                reason: e.to_string(),
            },
        });
    }

    fn fetch_range_inner(&self, start: Date, end: Date) -> Result<(), ProviderError> {
        let store = self.open()?;
        for account in store.accounts().map_err(store_error)? {
            let Some(provider) = self.providers.get(&account.provider) else {
                continue;
            };
            let token = self.token_for(&store, &account)?;
            for calendar in store.calendars_of(account.id).map_err(store_error)? {
                if !calendar.visible {
                    continue;
                }
                let events = provider.fetch_range(&token, &calendar, start, end)?;
                store
                    .transaction(|st| {
                        for remote in &events {
                            let remote = mark_self(remote.clone(), &account.email);
                            st.apply_remote_event(calendar.id, &remote.event, &remote.attendees)?;
                        }
                        Ok(())
                    })
                    .map_err(store_error)?;
            }
        }
        Ok(())
    }

    /// FR-018: sends the queued changes of every account that has some. Returns the number
    /// of accepted changes per account.
    pub fn push_all(&self) -> Vec<(i64, Result<usize, ProviderError>)> {
        let store = match self.open() {
            Ok(store) => store,
            Err(e) => return vec![(0, Err(e))],
        };
        let accounts = match store.accounts_with_queued_changes() {
            Ok(accounts) => accounts,
            Err(e) => return vec![(0, Err(store_error(e)))],
        };
        accounts
            .into_iter()
            .map(|id| (id, self.push_account(id)))
            .collect()
    }

    /// Sends one account's queued changes in their order (FR-031).
    pub fn push_account(&self, account_id: i64) -> Result<usize, ProviderError> {
        let store = self.open()?;
        let account = store
            .account(account_id)
            .map_err(store_error)?
            .ok_or_else(|| ProviderError::Other(format!("account {account_id} not found")))?;
        self.push(&store, &account)
    }

    /// The queued changes of one account, oldest first. A network or service error stops at
    /// that change so the order holds; a permanent error marks it failed and goes on
    /// (data-model.md state transitions).
    fn push(&self, store: &Store, account: &Account) -> Result<usize, ProviderError> {
        store.requeue_sending(account.id).map_err(store_error)?;
        let changes: Vec<PendingChange> = store
            .pending_changes(account.id)
            .map_err(store_error)?
            .into_iter()
            .filter(|c| c.state == ChangeState::Queued)
            .collect();
        if changes.is_empty() {
            return Ok(0);
        }
        let provider = self.providers.get(&account.provider).ok_or_else(|| {
            ProviderError::Other(format!("{} is not configured", account.provider))
        })?;
        let token = self.token_for(store, account)?;
        // Changes of an event whose earlier change is in conflict wait for the user (FR-033).
        let mut held: HashSet<i64> = store
            .changes_in_state(ChangeState::Conflict)
            .map_err(store_error)?
            .iter()
            .map(|c| c.event_id)
            .collect();
        let mut accepted = 0;
        for change in changes {
            if held.contains(&change.event_id) {
                continue;
            }
            // Reread: an earlier accepted change may have re-based this one.
            let Some(change) = store.pending_change(change.id).map_err(store_error)? else {
                continue;
            };
            let Some((calendar, mut write)) = self.prepare(store, &change)? else {
                continue;
            };
            let event = store.event(change.event_id).map_err(store_error)?;
            let Some(event) = event else {
                continue;
            };
            store
                .set_change_state(change.id, ChangeState::Sending, None)
                .map_err(store_error)?;
            // FR-033: look at the provider's version first; a 412 means look again.
            let mut outcome = None;
            for attempt in 0..2 {
                let checked = conflicts::check(
                    provider.as_ref(),
                    &token,
                    &calendar,
                    &change,
                    &event,
                    attempt == 0,
                );
                match checked {
                    Ok(Check::Send { etag }) => {
                        set_etag(&mut write, etag);
                        match provider.write(&token, &calendar, &write) {
                            Err(ProviderError::PreconditionFailed) if attempt == 0 => continue,
                            Err(ProviderError::PreconditionFailed) => {
                                outcome = Some(Outcome::Conflict(None));
                            }
                            other => outcome = Some(Outcome::Sent(other)),
                        }
                    }
                    Ok(Check::AlreadyDone) => outcome = Some(Outcome::Sent(Ok(None))),
                    Ok(Check::Conflict { remote }) => {
                        outcome = Some(Outcome::Conflict(remote.map(|r| *r)));
                    }
                    Err(e) => outcome = Some(Outcome::Sent(Err(e))),
                }
                break;
            }
            match outcome.unwrap_or(Outcome::Conflict(None)) {
                Outcome::Conflict(remote) => {
                    let remote = remote.map(|r| mark_self(r, &account.email).snapshot());
                    store
                        .record_conflict(change.id, remote.as_ref(), self.now())
                        .map_err(store_error)?;
                    held.insert(change.event_id);
                    self.notify(Notice::DataChanged);
                }
                Outcome::Sent(Ok(remote)) => {
                    let remote = remote.map(|r| mark_self(r, &account.email).snapshot());
                    store
                        .accept_change(change.id, remote.as_ref())
                        .map_err(store_error)?;
                    accepted += 1;
                    self.notify(Notice::DataChanged);
                }
                Outcome::Sent(Err(
                    e @ (ProviderError::Offline(_)
                    | ProviderError::Retryable { .. }
                    | ProviderError::AuthExpired
                    | ProviderError::ConsentRequired(_)),
                )) => {
                    store
                        .set_change_state(change.id, ChangeState::Queued, None)
                        .map_err(store_error)?;
                    return Err(e);
                }
                Outcome::Sent(Err(e)) => {
                    store
                        .set_change_state(change.id, ChangeState::Failed, Some(&e.to_string()))
                        .map_err(store_error)?;
                    held.insert(change.event_id);
                    self.notify(Notice::DataChanged);
                }
            }
        }
        Ok(accepted)
    }

    /// FR-033: the user's choice for a conflict. "Keep mine" sends the change again on the
    /// provider's version; "keep theirs" drops it and shows the provider's version.
    pub fn resolve_conflict(&self, change_id: i64, keep: Keep) -> Result<(), ProviderError> {
        let store = self.open()?;
        let Some(change) = store.pending_change(change_id).map_err(store_error)? else {
            return Ok(());
        };
        match keep {
            Keep::Mine => store.keep_mine(change_id),
            Keep::Theirs => store.keep_theirs(change_id),
        }
        .map_err(store_error)?;
        self.notify(Notice::DataChanged);
        if keep == Keep::Mine {
            self.push_account(change.account_id)?;
        }
        Ok(())
    }

    /// The calendar and the request for one change; `None` when its event is gone.
    fn prepare(
        &self,
        store: &Store,
        change: &PendingChange,
    ) -> Result<Option<(Calendar, Write)>, ProviderError> {
        let Some(event) = store.event(change.event_id).map_err(store_error)? else {
            return Ok(None);
        };
        let calendar = store
            .calendar(event.calendar_id)
            .map_err(store_error)?
            .ok_or(ProviderError::CalendarGone)?;
        let invalid = || ProviderError::Other(format!("change {} cannot be read", change.id));
        let target = || -> Result<Target, ProviderError> {
            Ok(Target {
                master: store.series_master(&event).map_err(store_error)?,
                attendees: store.attendees(event.id).map_err(store_error)?,
                etag: change.base_etag.clone(),
                event: event.clone(),
            })
        };
        let write = match change.op {
            ChangeOp::Create => Write::Create {
                draft: change.draft().ok_or_else(invalid)?,
            },
            ChangeOp::Update => Write::Update {
                target: target()?,
                scope: change.scope,
                draft: change.draft().ok_or_else(invalid)?,
            },
            ChangeOp::Delete => Write::Delete {
                target: target()?,
                scope: change.scope,
            },
            ChangeOp::Respond => {
                let target = target()?;
                let self_email = target
                    .attendees
                    .iter()
                    .find(|a| a.is_self)
                    .map(|a| a.email.clone())
                    .or_else(|| {
                        store
                            .account(change.account_id)
                            .ok()
                            .flatten()
                            .map(|a| a.email)
                    })
                    .ok_or_else(invalid)?;
                Write::Respond {
                    target,
                    response: change.response().ok_or_else(invalid)?,
                    self_email,
                }
            }
        };
        Ok(Some((calendar, write)))
    }

    /// A usable access token, marking the account when the user must sign in again (FR-006).
    pub fn token_for(&self, store: &Store, account: &Account) -> Result<String, ProviderError> {
        match self.tokens.access_token(account) {
            Err(ProviderError::AuthExpired) => {
                store
                    .set_account_status(account.id, AccountStatus::ReauthRequired, None)
                    .map_err(store_error)?;
                Err(ProviderError::AuthExpired)
            }
            Err(ProviderError::ConsentRequired(detail)) => {
                store
                    .set_account_status(account.id, AccountStatus::ConsentRequired, Some(&detail))
                    .map_err(store_error)?;
                Err(ProviderError::ConsentRequired(detail))
            }
            other => other,
        }
    }

    fn pull(&self, store: &Store, account: &Account) -> Result<(), ProviderError> {
        let provider = self.providers.get(&account.provider).ok_or_else(|| {
            ProviderError::Other(format!("{} is not configured", account.provider))
        })?;
        let token = self.token_for(store, account)?;

        let remote_calendars = provider.list_calendars(&token)?;
        let keep: HashSet<&str> = remote_calendars
            .iter()
            .map(|c| c.remote_id.as_str())
            .collect();
        store
            .transaction(|st| {
                for calendar in &remote_calendars {
                    st.upsert_calendar(account.id, calendar)?;
                }
                for local in st.calendars_of(account.id)? {
                    if !keep.contains(local.remote_id.as_str()) {
                        st.remove_calendar(local.id)?;
                    }
                }
                Ok(())
            })
            .map_err(store_error)?;

        let window = self.window();
        for calendar in store.calendars_of(account.id).map_err(store_error)? {
            if !keep.contains(calendar.remote_id.as_str()) {
                continue;
            }
            let same_window = calendar.window_start == Some(window.start)
                && calendar.window_end == Some(window.end);
            let cursor = if same_window {
                calendar.sync_cursor.as_deref()
            } else {
                None
            };
            let batch = match provider.sync_events(&token, &calendar, window, cursor) {
                Err(ProviderError::CursorExpired) if cursor.is_some() => {
                    provider.sync_events(&token, &calendar, window, None)?
                }
                Err(ProviderError::NotFound) => return Err(ProviderError::CalendarGone),
                other => other?,
            };
            store
                .transaction(|st| {
                    if !same_window {
                        st.prune_outside_window(calendar.id, window.start, window.end)?;
                    }
                    let mut seen = HashSet::new();
                    for remote in &batch.upserts {
                        if let Some(id) = &remote.event.remote_id {
                            seen.insert(id.clone());
                        }
                        let remote = mark_self(remote.clone(), &account.email);
                        st.apply_remote_event(calendar.id, &remote.event, &remote.attendees)?;
                    }
                    for remote_id in &batch.deletes {
                        st.delete_remote_event(calendar.id, remote_id)?;
                    }
                    for series in &batch.series_refreshed {
                        st.delete_series_except(calendar.id, series, &seen)?;
                    }
                    if batch.full {
                        st.delete_synced_events_except(calendar.id, &seen)?;
                    }
                    st.set_calendar_cursor(
                        calendar.id,
                        batch.cursor.as_deref(),
                        Some((window.start, window.end)),
                    )
                })
                .map_err(store_error)?;
        }
        Ok(())
    }
}
