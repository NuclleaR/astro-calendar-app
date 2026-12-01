//! T026: a scripted fake provider for sync-engine tests.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use astro_core::model::{Calendar, EventDraft, EventKind, EventTime, NewCalendar, NewEvent};
use astro_daemon::provider::{Provider, ProviderError, RemoteEvent, SyncBatch, Window, Write};
use jiff::Timestamp;
use jiff::civil::Date;

/// A recorded `sync_events` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncCall {
    pub calendar: String,
    pub window: Window,
    pub cursor: Option<String>,
}

pub struct FakeProvider {
    pub calendars: Mutex<Result<Vec<NewCalendar>, ProviderError>>,
    batches: Mutex<HashMap<String, VecDeque<Result<SyncBatch, ProviderError>>>>,
    pub events: Mutex<HashMap<String, RemoteEvent>>,
    pub calls: Mutex<Vec<SyncCall>>,
    /// Answer for `fetch_range`, the same for every calendar.
    pub range: Mutex<Result<Vec<RemoteEvent>, ProviderError>>,
    /// Every `write` in the order it came.
    pub writes: Mutex<Vec<Write>>,
    /// Scripted answers for the next writes; without one a write succeeds.
    write_results: Mutex<VecDeque<Result<Option<RemoteEvent>, ProviderError>>>,
    /// Number of `get_event` calls.
    pub gets: Mutex<usize>,
}

impl FakeProvider {
    pub fn with_calendars(calendars: Vec<NewCalendar>) -> FakeProvider {
        FakeProvider {
            calendars: Mutex::new(Ok(calendars)),
            batches: Mutex::default(),
            events: Mutex::default(),
            calls: Mutex::default(),
            range: Mutex::new(Ok(Vec::new())),
            writes: Mutex::default(),
            write_results: Mutex::default(),
            gets: Mutex::default(),
        }
    }

    /// Queues the answer for the next `write`.
    pub fn push_write(&self, result: Result<Option<RemoteEvent>, ProviderError>) {
        self.write_results.lock().unwrap().push_back(result);
    }

    pub fn writes(&self) -> Vec<Write> {
        self.writes.lock().unwrap().clone()
    }

    /// Sets what `get_event` returns for a remote id; `None` means deleted.
    pub fn set_event(&self, remote_id: &str, event: Option<RemoteEvent>) {
        let mut events = self.events.lock().unwrap();
        match event {
            Some(event) => {
                events.insert(remote_id.to_owned(), event);
            }
            None => {
                events.remove(remote_id);
            }
        }
    }

    pub fn set_calendars(&self, result: Result<Vec<NewCalendar>, ProviderError>) {
        *self.calendars.lock().unwrap() = result;
    }

    /// Queues the next answer for `sync_events` on `calendar`.
    pub fn push(&self, calendar: &str, batch: Result<SyncBatch, ProviderError>) {
        self.batches
            .lock()
            .unwrap()
            .entry(calendar.to_owned())
            .or_default()
            .push_back(batch);
    }

    pub fn calls(&self) -> Vec<SyncCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Provider for FakeProvider {
    fn list_calendars(&self, _token: &str) -> Result<Vec<NewCalendar>, ProviderError> {
        self.calendars.lock().unwrap().clone()
    }

    fn sync_events(
        &self,
        _token: &str,
        calendar: &Calendar,
        window: Window,
        cursor: Option<&str>,
    ) -> Result<SyncBatch, ProviderError> {
        self.calls.lock().unwrap().push(SyncCall {
            calendar: calendar.remote_id.clone(),
            window,
            cursor: cursor.map(str::to_owned),
        });
        self.batches
            .lock()
            .unwrap()
            .get_mut(&calendar.remote_id)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Ok(SyncBatch::default()))
    }

    fn fetch_range(
        &self,
        _token: &str,
        _calendar: &Calendar,
        _start: Date,
        _end: Date,
    ) -> Result<Vec<RemoteEvent>, ProviderError> {
        self.range.lock().unwrap().clone()
    }

    fn get_event(
        &self,
        _token: &str,
        _calendar: &Calendar,
        remote_id: &str,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        *self.gets.lock().unwrap() += 1;
        Ok(self.events.lock().unwrap().get(remote_id).cloned())
    }

    fn write(
        &self,
        _token: &str,
        _calendar: &Calendar,
        write: &Write,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        self.writes.lock().unwrap().push(write.clone());
        if let Some(result) = self.write_results.lock().unwrap().pop_front() {
            return result;
        }
        let n = self.writes.lock().unwrap().len();
        let result = match write {
            Write::Create { draft } => Some(from_draft(&format!("new-{n}"), draft, "v1")),
            Write::Update { target, draft, .. } => target
                .event
                .remote_id
                .as_deref()
                .map(|id| from_draft(id, draft, &format!("v{n}"))),
            Write::Delete { target, .. } => {
                if let Some(id) = &target.event.remote_id {
                    self.events.lock().unwrap().remove(id);
                }
                None
            }
            Write::Respond { .. } => None,
        };
        // The provider now has this version, as `get_event` will report.
        if let Some(remote) = &result
            && let Some(id) = &remote.event.remote_id
        {
            self.events
                .lock()
                .unwrap()
                .insert(id.clone(), remote.clone());
        }
        Ok(result)
    }
}

/// The provider's version of a written draft.
pub fn from_draft(remote_id: &str, draft: &EventDraft, etag: &str) -> RemoteEvent {
    let mut event = NewEvent::timed(
        Some(remote_id.to_owned()),
        EventKind::Single,
        &draft.title,
        draft.start,
        draft.end,
    );
    event.all_day = draft.all_day;
    event.location = draft.location.clone();
    event.description = draft.description.clone();
    event.time_zone = draft.time_zone.clone();
    event.etag = Some(etag.to_owned());
    RemoteEvent {
        event,
        attendees: Vec::new(),
    }
}

pub fn cal(remote_id: &str) -> NewCalendar {
    NewCalendar {
        remote_id: remote_id.to_owned(),
        name: remote_id.to_owned(),
        provider_color: "#3366cc".to_owned(),
        writable: true,
        default_reminders: None,
    }
}

pub fn remote(remote_id: &str, title: &str, start: &str, end: &str) -> RemoteEvent {
    RemoteEvent {
        event: NewEvent::timed(
            Some(remote_id.to_owned()),
            EventKind::Single,
            title,
            EventTime::At(start.parse::<Timestamp>().unwrap()),
            EventTime::At(end.parse::<Timestamp>().unwrap()),
        ),
        attendees: Vec::new(),
    }
}

pub fn batch(upserts: Vec<RemoteEvent>, deletes: &[&str], cursor: &str, full: bool) -> SyncBatch {
    SyncBatch {
        upserts,
        deletes: deletes.iter().map(|d| (*d).to_owned()).collect(),
        cursor: Some(cursor.to_owned()),
        full,
        series_refreshed: Vec::new(),
    }
}
