//! T026: a scripted fake provider for sync-engine tests.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use astro_core::model::{Calendar, EventKind, EventTime, NewCalendar, NewEvent};
use astro_daemon::provider::{Provider, ProviderError, RemoteEvent, SyncBatch, Window};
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
}

impl FakeProvider {
    pub fn with_calendars(calendars: Vec<NewCalendar>) -> FakeProvider {
        FakeProvider {
            calendars: Mutex::new(Ok(calendars)),
            batches: Mutex::default(),
            events: Mutex::default(),
            calls: Mutex::default(),
            range: Mutex::new(Ok(Vec::new())),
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
        Ok(self.events.lock().unwrap().get(remote_id).cloned())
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
