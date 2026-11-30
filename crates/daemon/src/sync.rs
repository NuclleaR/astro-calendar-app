//! The sync engine: pull provider changes into the store (research R7, R8).
//!
//! One worker thread per account; requests inside an account run one after another.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use astro_core::ipc::Notice;
use astro_core::model::{Account, AccountStatus, Provider as ProviderKind};
use astro_core::store::{Store, StoreError};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::provider::{Provider, ProviderError, Window};

/// Hands out access tokens for accounts (refreshing them when needed).
pub trait TokenSource: Send + Sync {
    fn access_token(&self, account: &Account) -> Result<String, ProviderError>;
}

/// Where the engine sends notices for connected apps.
pub type NoticeSink = Arc<dyn Fn(Notice) + Send + Sync>;
/// The engine's clock (injected in tests).
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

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

        let result = self.pull(&store, &account);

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
                            st.apply_remote_event(calendar.id, &remote.event, &remote.attendees)?;
                        }
                        Ok(())
                    })
                    .map_err(store_error)?;
            }
        }
        Ok(())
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
