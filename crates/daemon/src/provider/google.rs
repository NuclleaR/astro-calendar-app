//! Google Calendar client (contracts/providers.md, research R8).
//!
//! Events are listed with `singleEvents=false`: each recurring master is expanded on the server
//! with `events.instances` for the window, so no local recurrence rules are needed.

use std::collections::HashSet;

use astro_core::model::{
    Attendee, Calendar, ChangeScope, EventDraft, EventKind, EventSyncState, EventTime, NewCalendar,
    NewEvent, Repeat, Response,
};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::{
    Provider, ProviderError, RemoteEvent, SyncBatch, Target, Window, Write, draft_zone, in_window,
    shifted_series_times,
};
use crate::http::{Http, Method};
use crate::oauth::percent_encode;

pub const GOOGLE_BASE: &str = "https://www.googleapis.com/calendar/v3";

/// Google's default calendar color, for entries without `backgroundColor`.
const DEFAULT_COLOR: &str = "#039be5";

pub struct GoogleCalendar {
    http: Http,
    base: String,
}

impl GoogleCalendar {
    pub fn new(http: Http) -> GoogleCalendar {
        GoogleCalendar::with_base(http, GOOGLE_BASE)
    }

    /// For tests: a different base URL.
    pub fn with_base(http: Http, base: &str) -> GoogleCalendar {
        GoogleCalendar {
            http,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    fn get(&self, url: &str, token: &str) -> Result<Value, ProviderError> {
        Ok(self.http.request(Method::Get, url, token, &[], None)?.body)
    }

    /// Follows `nextPageToken`; returns all items and the last page.
    fn get_pages(
        &self,
        url: &str,
        query: &str,
        token: &str,
    ) -> Result<(Vec<Value>, Value), ProviderError> {
        let mut items = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let mut params: Vec<String> = Vec::new();
            if !query.is_empty() {
                params.push(query.to_owned());
            }
            if let Some(page) = &page_token {
                params.push(format!("pageToken={}", percent_encode(page)));
            }
            let full = if params.is_empty() {
                url.to_owned()
            } else {
                format!("{url}?{}", params.join("&"))
            };
            let body = self.get(&full, token)?;
            if let Some(values) = body.get("items").and_then(Value::as_array) {
                items.extend(values.iter().cloned());
            }
            match str_at(&body, "/nextPageToken") {
                Some(next) => page_token = Some(next.to_owned()),
                None => return Ok((items, body)),
            }
        }
    }

    fn events_url(&self, calendar: &Calendar) -> String {
        format!(
            "{}/calendars/{}/events",
            self.base,
            percent_encode(&calendar.remote_id)
        )
    }

    /// The occurrences of `master` in the window (research R8).
    fn instances(
        &self,
        token: &str,
        calendar: &Calendar,
        master: &RemoteEvent,
        window: Window,
    ) -> Result<Vec<RemoteEvent>, ProviderError> {
        let master_id = master.event.remote_id.as_deref().unwrap_or_default();
        let url = format!(
            "{}/{}/instances",
            self.events_url(calendar),
            percent_encode(master_id)
        );
        let query = format!(
            "timeMin={}&timeMax={}",
            day_start(window.start),
            day_start(window.end)
        );
        let (items, _) = self.get_pages(&url, &query, token)?;
        Ok(items
            .iter()
            .filter(|item| !is_cancelled(item))
            .filter_map(|item| map_event(item, calendar))
            .map(|mut remote| {
                remote.event.kind = if differs_from_master(&remote.event, &master.event) {
                    EventKind::Exception
                } else {
                    EventKind::Occurrence
                };
                remote.event.series_remote_id = Some(master_id.to_owned());
                remote
            })
            .collect())
    }
}

/// Midnight UTC of a day, percent-encoded for a query (as the Graph client uses).
fn day_start(day: Date) -> String {
    percent_encode(&format!("{day}T00:00:00Z"))
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn is_cancelled(value: &Value) -> bool {
    str_at(value, "/status") == Some("cancelled")
}

/// Popup reminders only; Google sends email reminders itself (spec Assumptions).
fn popup_minutes(list: Option<&Value>) -> Vec<i64> {
    list.and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|r| str_at(r, "/method") == Some("popup"))
                .filter_map(|r| r.get("minutes").and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default()
}

fn map_calendar(value: &Value) -> Option<NewCalendar> {
    if value.get("deleted").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let remote_id = str_at(value, "/id")?.to_owned();
    let color = str_at(value, "/backgroundColor")
        .filter(|c| c.len() == 7 && c.starts_with('#'))
        .map_or_else(|| DEFAULT_COLOR.to_owned(), str::to_lowercase);
    Some(NewCalendar {
        name: str_at(value, "/summaryOverride")
            .or_else(|| str_at(value, "/summary"))
            .unwrap_or(&remote_id)
            .to_owned(),
        provider_color: color,
        writable: matches!(str_at(value, "/accessRole"), Some("owner" | "writer")),
        default_reminders: value
            .get("defaultReminders")
            .map(|list| popup_minutes(Some(list))),
        remote_id,
    })
}

fn map_response(text: Option<&str>) -> Response {
    match text {
        Some("accepted") => Response::Accepted,
        Some("declined") => Response::Declined,
        Some("tentative") => Response::Tentative,
        Some("needsAction") => Response::NeedsAction,
        _ => Response::None,
    }
}

/// A Google `EventDateTime`: `date` for all-day, `dateTime` (RFC 3339) otherwise.
fn parse_time(value: &Value) -> Option<EventTime> {
    if let Some(day) = str_at(value, "/date") {
        return day.parse::<Date>().ok().map(EventTime::Date);
    }
    str_at(value, "/dateTime")?
        .parse::<Timestamp>()
        .ok()
        .map(EventTime::At)
}

/// Maps a Google event that is not cancelled; `None` if it lacks the required fields.
pub fn map_event(value: &Value, calendar: &Calendar) -> Option<RemoteEvent> {
    let remote_id = str_at(value, "/id")?.to_owned();
    let start = parse_time(value.get("start")?)?;
    let end = parse_time(value.get("end")?)?;
    let series = str_at(value, "/recurringEventId").map(str::to_owned);
    let recurrence = value.get("recurrence").filter(|r| r.is_array());
    let kind = if recurrence.is_some() {
        EventKind::Master
    } else if series.is_some() {
        // Listed on its own next to its master: the occurrence was changed individually.
        EventKind::Exception
    } else {
        EventKind::Single
    };
    let attendees: Vec<Attendee> = value
        .get("attendees")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    let email = str_at(a, "/email")?.to_owned();
                    email.contains('@').then(|| Attendee {
                        name: str_at(a, "/displayName").map(str::to_owned),
                        response: map_response(str_at(a, "/responseStatus")),
                        is_self: a.get("self").and_then(Value::as_bool).unwrap_or(false),
                        is_organizer: a.get("organizer").and_then(Value::as_bool).unwrap_or(false),
                        email,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let my_response = if value.pointer("/organizer/self").and_then(Value::as_bool) == Some(true) {
        Response::Organizer
    } else {
        attendees
            .iter()
            .find(|a| a.is_self)
            .map_or(Response::None, |a| a.response)
    };
    let reminder_minutes = value.get("reminders").map(|reminders| {
        if reminders.get("useDefault").and_then(Value::as_bool) == Some(true) {
            calendar.default_reminders.clone().unwrap_or_default()
        } else {
            popup_minutes(reminders.get("overrides"))
        }
    });
    let event = NewEvent {
        remote_id: Some(remote_id),
        kind,
        series_remote_id: series,
        original_start: value.get("originalStartTime").and_then(parse_time),
        title: str_at(value, "/summary").unwrap_or("").to_owned(),
        all_day: matches!(start, EventTime::Date(_)),
        start,
        end,
        time_zone: str_at(value, "/start/timeZone")
            .filter(|name| TimeZone::get(name).is_ok())
            .map(str::to_owned),
        location: str_at(value, "/location").unwrap_or("").to_owned(),
        description: str_at(value, "/description").unwrap_or("").to_owned(),
        recurrence: recurrence.map(Value::to_string),
        organizer_email: str_at(value, "/organizer/email").map(str::to_owned),
        my_response,
        reminder_minutes,
        etag: str_at(value, "/etag").map(str::to_owned),
        sync_state: EventSyncState::Synced,
    };
    Some(RemoteEvent { event, attendees })
}

fn duration(event: &NewEvent) -> Option<jiff::SignedDuration> {
    match (event.start, event.end) {
        (EventTime::At(s), EventTime::At(e)) => Some(e.duration_since(s)),
        (EventTime::Date(s), EventTime::Date(e)) => s
            .until(e)
            .ok()
            .map(|span| jiff::SignedDuration::from_hours(i64::from(span.get_days()) * 24)),
        _ => None,
    }
}

/// An occurrence with its own time, length, title, place or notes was changed individually.
fn differs_from_master(occurrence: &NewEvent, master: &NewEvent) -> bool {
    occurrence
        .original_start
        .is_some_and(|o| o != occurrence.start)
        || duration(occurrence) != duration(master)
        || occurrence.title != master.title
        || occurrence.location != master.location
        || occurrence.description != master.description
}

/// A Google `EventDateTime`: the local time with its offset and the IANA zone, or a date.
fn google_time(time: &EventTime, draft: &EventDraft) -> Value {
    match time {
        EventTime::Date(day) => json!({ "date": day.to_string() }),
        EventTime::At(ts) => {
            let local = ts
                .to_zoned_datetime(draft_zone(draft))
                .strftime("%Y-%m-%dT%H:%M:%S%:z")
                .to_string();
            json!({
                "dateTime": local,
                "timeZone": draft.time_zone.as_deref().unwrap_or("UTC"),
            })
        }
    }
}

fn response_text(response: Response) -> Option<&'static str> {
    match response {
        Response::Accepted => Some("accepted"),
        Response::Declined => Some("declined"),
        Response::Tentative => Some("tentative"),
        Response::NeedsAction => Some("needsAction"),
        Response::None | Response::Organizer => None,
    }
}

fn event_body(draft: &EventDraft, start: &EventTime, end: &EventTime) -> Value {
    json!({
        "summary": draft.title,
        "description": draft.description,
        "location": draft.location,
        "start": google_time(start, draft),
        "end": google_time(end, draft),
    })
}

/// The full attendee list (FR-020): the user's own and the organiser's entries, then the
/// draft's addresses; known answers are kept so they are not reset.
fn attendees_body(draft: &EventDraft, known: &[Attendee]) -> Value {
    let entry = |email: &str, known: Option<&Attendee>| {
        let mut entry = json!({ "email": email });
        if let Some(status) = known.and_then(|a| response_text(a.response)) {
            entry["responseStatus"] = json!(status);
        }
        entry
    };
    let mut list: Vec<Value> = known
        .iter()
        .filter(|a| a.is_self || a.is_organizer)
        .map(|a| entry(&a.email, Some(a)))
        .collect();
    for email in &draft.attendees {
        let already = known
            .iter()
            .any(|a| (a.is_self || a.is_organizer) && a.email.eq_ignore_ascii_case(email));
        if !already {
            let found = known.iter().find(|a| a.email.eq_ignore_ascii_case(email));
            list.push(entry(email, found));
        }
    }
    Value::Array(list)
}

/// The RRULE parts without `COUNT` and `UNTIL`.
fn rule_parts(line: &str) -> Vec<&str> {
    line.trim_start_matches("RRULE:")
        .split(';')
        .filter(|part| {
            !part.starts_with("COUNT=") && !part.starts_with("UNTIL=") && !part.is_empty()
        })
        .collect()
}

fn recurrence_lines(text: Option<&str>) -> Result<Vec<String>, ProviderError> {
    text.and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
        .ok_or_else(|| ProviderError::Other("the series has no recurrence".into()))
}

impl GoogleCalendar {
    fn event_url(&self, calendar: &Calendar, remote_id: &str) -> String {
        format!(
            "{}/{}?sendUpdates=all",
            self.events_url(calendar),
            percent_encode(remote_id)
        )
    }

    fn send(
        &self,
        method: Method,
        url: &str,
        token: &str,
        etag: Option<&str>,
        body: Option<&Value>,
    ) -> Result<Value, ProviderError> {
        let headers: Vec<(&str, &str)> = etag.map(|e| ("If-Match", e)).into_iter().collect();
        Ok(self.http.request(method, url, token, &headers, body)?.body)
    }

    fn insert(
        &self,
        token: &str,
        calendar: &Calendar,
        body: &Value,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let url = format!("{}?sendUpdates=all", self.events_url(calendar));
        let created = self.send(Method::Post, &url, token, None, Some(body))?;
        Ok(map_event(&created, calendar))
    }

    /// Ends the series one second (or one day) before the split occurrence with `UNTIL`;
    /// `None` when the occurrence is the series' first one. Returns the master's RRULE lines.
    fn end_series(
        &self,
        token: &str,
        calendar: &Calendar,
        target: &Target,
    ) -> Result<Option<Vec<String>>, ProviderError> {
        let master = target.master()?;
        let lines = recurrence_lines(master.recurrence.as_deref())?;
        let position = target.event.series_position();
        let until = match (position, master.start) {
            (EventTime::At(at), EventTime::At(first)) if at > first => at
                .checked_sub(jiff::SignedDuration::from_secs(1))
                .ok()
                .map(|t| t.strftime("%Y%m%dT%H%M%SZ").to_string()),
            (EventTime::Date(day), EventTime::Date(first)) if day > first => day
                .yesterday()
                .ok()
                .map(|d| d.strftime("%Y%m%d").to_string()),
            _ => None,
        };
        let Some(until) = until else {
            return Ok(None);
        };
        let ended: Vec<String> = lines
            .iter()
            .map(|line| {
                if line.starts_with("RRULE:") {
                    let until = format!("UNTIL={until}");
                    let mut parts = rule_parts(line);
                    parts.push(&until);
                    format!("RRULE:{}", parts.join(";"))
                } else {
                    line.clone()
                }
            })
            .collect();
        self.send(
            Method::Patch,
            &self.event_url(calendar, target.master_id()?),
            token,
            master.etag.as_deref(),
            Some(&json!({ "recurrence": ended })),
        )?;
        Ok(Some(lines))
    }

    fn update(
        &self,
        token: &str,
        calendar: &Calendar,
        target: &Target,
        scope: ChangeScope,
        draft: &EventDraft,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let mut body = event_body(draft, &draft.start, &draft.end);
        if target.attendees_changed(draft) {
            body["attendees"] = attendees_body(draft, &target.attendees);
        }
        let series = match scope {
            ChangeScope::Following => match self.end_series(token, calendar, target)? {
                Some(lines) => {
                    // The new series keeps the rule and its end date, not its count.
                    let next: Vec<String> = lines
                        .iter()
                        .filter(|line| line.starts_with("RRULE:"))
                        .map(|line| {
                            let until = line
                                .trim_start_matches("RRULE:")
                                .split(';')
                                .find(|p| p.starts_with("UNTIL="));
                            let mut parts = rule_parts(line);
                            parts.extend(until);
                            format!("RRULE:{}", parts.join(";"))
                        })
                        .collect();
                    body["recurrence"] = json!(next);
                    body["attendees"] = attendees_body(draft, &target.attendees);
                    return self.insert(token, calendar, &body);
                }
                None => true,
            },
            ChangeScope::Series => true,
            ChangeScope::This | ChangeScope::None => false,
        };
        let (url, etag) = if series {
            match target
                .master
                .as_ref()
                .and_then(|master| shifted_series_times(draft, &target.event, master))
            {
                Some((start, end)) => {
                    body["start"] = google_time(&start, draft);
                    body["end"] = google_time(&end, draft);
                }
                None => {
                    let fields = body.as_object_mut().expect("an object");
                    fields.remove("start");
                    fields.remove("end");
                }
            }
            (
                self.event_url(calendar, target.master_id()?),
                target.master.as_ref().and_then(|m| m.etag.clone()),
            )
        } else {
            (
                self.event_url(calendar, own_id(target)?),
                target.etag.clone(),
            )
        };
        let updated = self.send(Method::Patch, &url, token, etag.as_deref(), Some(&body))?;
        Ok(map_event(&updated, calendar))
    }

    fn delete(
        &self,
        token: &str,
        calendar: &Calendar,
        target: &Target,
        scope: ChangeScope,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let result = match scope {
            ChangeScope::Following => match self.end_series(token, calendar, target)? {
                Some(_) => return Ok(None),
                None => self.send(
                    Method::Delete,
                    &self.event_url(calendar, target.master_id()?),
                    token,
                    None,
                    None,
                ),
            },
            ChangeScope::Series => self.send(
                Method::Delete,
                &self.event_url(calendar, target.master_id()?),
                token,
                None,
                None,
            ),
            // One occurrence is cancelled, not deleted (contracts/providers.md).
            ChangeScope::This => self.send(
                Method::Patch,
                &self.event_url(calendar, own_id(target)?),
                token,
                target.etag.as_deref(),
                Some(&json!({ "status": "cancelled" })),
            ),
            ChangeScope::None => self.send(
                Method::Delete,
                &self.event_url(calendar, own_id(target)?),
                token,
                None,
                None,
            ),
        };
        match result {
            // 410 Gone maps to CursorExpired: the event is deleted already.
            Ok(_) | Err(ProviderError::NotFound | ProviderError::CursorExpired) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// The remote id of the row itself; a new event has none until its create is accepted.
fn own_id(target: &Target) -> Result<&str, ProviderError> {
    target
        .event
        .remote_id
        .as_deref()
        .ok_or_else(|| ProviderError::Other("the event was not created in the provider yet".into()))
}

fn rrule_for(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Daily => "RRULE:FREQ=DAILY",
        Repeat::Weekly => "RRULE:FREQ=WEEKLY",
        Repeat::Monthly => "RRULE:FREQ=MONTHLY",
        Repeat::Yearly => "RRULE:FREQ=YEARLY",
    }
}

impl Provider for GoogleCalendar {
    /// The whole calendar list on every sync, like Graph: the engine removes calendars that are
    /// no longer listed.
    fn list_calendars(&self, token: &str) -> Result<Vec<NewCalendar>, ProviderError> {
        let url = format!("{}/users/me/calendarList", self.base);
        let (items, _) = self.get_pages(&url, "", token)?;
        Ok(items.iter().filter_map(map_calendar).collect())
    }

    fn sync_events(
        &self,
        token: &str,
        calendar: &Calendar,
        window: Window,
        cursor: Option<&str>,
    ) -> Result<SyncBatch, ProviderError> {
        let query = match cursor {
            None => format!(
                "singleEvents=false&showDeleted=true&timeMin={}",
                day_start(window.start)
            ),
            Some(sync_token) => format!(
                "singleEvents=false&showDeleted=true&syncToken={}",
                percent_encode(sync_token)
            ),
        };
        let (items, last) = self.get_pages(&self.events_url(calendar), &query, token)?;
        let mut batch = SyncBatch {
            full: cursor.is_none(),
            cursor: str_at(&last, "/nextSyncToken").map(str::to_owned),
            ..SyncBatch::default()
        };
        let mut masters = Vec::new();
        let mut listed = HashSet::new();
        for item in &items {
            let Some(id) = str_at(item, "/id") else {
                continue;
            };
            if is_cancelled(item) {
                batch.deletes.push(id.to_owned());
                if item.get("recurringEventId").is_none() {
                    // It may have been a series master: its occurrences go with it.
                    batch.series_refreshed.push(id.to_owned());
                }
                continue;
            }
            match map_event(item, calendar) {
                Some(remote) if remote.event.kind == EventKind::Master => {
                    masters.push(remote.clone());
                    batch.upserts.push(remote);
                }
                Some(remote) if in_window(&remote.event, window) => {
                    listed.insert(id.to_owned());
                    batch.upserts.push(remote);
                }
                // Moved out of the window: drop the local copy.
                Some(_) => batch.deletes.push(id.to_owned()),
                None => eprintln!("astro-daemon: skipped a Google event without times: {id}"),
            }
        }
        for master in &masters {
            for occurrence in self.instances(token, calendar, master, window)? {
                let listed_already = occurrence
                    .event
                    .remote_id
                    .as_ref()
                    .is_some_and(|id| listed.contains(id));
                if !listed_already {
                    batch.upserts.push(occurrence);
                }
            }
            if let Some(id) = &master.event.remote_id {
                batch.series_refreshed.push(id.clone());
            }
        }
        Ok(batch)
    }

    fn fetch_range(
        &self,
        token: &str,
        calendar: &Calendar,
        start: Date,
        end: Date,
    ) -> Result<Vec<RemoteEvent>, ProviderError> {
        let query = format!(
            "singleEvents=true&timeMin={}&timeMax={}",
            day_start(start),
            day_start(end)
        );
        let (items, _) = self.get_pages(&self.events_url(calendar), &query, token)?;
        Ok(items
            .iter()
            .filter(|item| !is_cancelled(item))
            .filter_map(|item| map_event(item, calendar))
            .map(|mut remote| {
                if remote.event.kind == EventKind::Exception {
                    // Expanded on the server: changed and unchanged occurrences look alike.
                    remote.event.kind = EventKind::Occurrence;
                }
                remote
            })
            .collect())
    }

    fn get_event(
        &self,
        token: &str,
        calendar: &Calendar,
        remote_id: &str,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let url = format!(
            "{}/{}",
            self.events_url(calendar),
            percent_encode(remote_id)
        );
        match self.get(&url, token) {
            Ok(body) if is_cancelled(&body) => Ok(None),
            Ok(body) => Ok(map_event(&body, calendar)),
            // 410 Gone: the event was deleted.
            Err(ProviderError::NotFound | ProviderError::CursorExpired) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write(
        &self,
        token: &str,
        calendar: &Calendar,
        write: &Write,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        match write {
            Write::Create { draft } => {
                let mut body = event_body(draft, &draft.start, &draft.end);
                if let Some(repeat) = draft.repeat {
                    body["recurrence"] = json!([rrule_for(repeat)]);
                }
                if !draft.attendees.is_empty() {
                    body["attendees"] = attendees_body(draft, &[]);
                }
                self.insert(token, calendar, &body)
            }
            Write::Update {
                target,
                scope,
                draft,
            } => self.update(token, calendar, target, *scope, draft),
            Write::Delete { target, scope } => self.delete(token, calendar, target, *scope),
            // Only the user's own entry; the others stay as they are (research R10).
            Write::Respond {
                target,
                response,
                self_email,
            } => {
                let status = response_text(*response)
                    .filter(|s| *s != "needsAction")
                    .ok_or_else(|| ProviderError::Other(format!("cannot answer {response}")))?;
                let body = json!({
                    "attendeesOmitted": true,
                    "attendees": [{ "email": self_email, "responseStatus": status }],
                });
                let updated = self.send(
                    Method::Patch,
                    &self.event_url(calendar, own_id(target)?),
                    token,
                    None,
                    Some(&body),
                )?;
                Ok(map_event(&updated, calendar))
            }
        }
    }
}
