//! Microsoft Graph calendar client (contracts/providers.md, research R7).

use astro_core::model::{
    Attendee, Calendar, ChangeScope, EventDraft, EventKind, EventTime, NewCalendar, NewEvent,
    Repeat, Response,
};
use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::{
    Provider, ProviderError, RemoteEvent, SyncBatch, Target, Window, Write, day_of, draft_zone,
    event_zone, shifted_series_times,
};
use crate::http::{Http, Method};
use crate::oauth::percent_encode;

pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";

/// Page size and plain-text bodies; times stay in UTC (no `outlook.timezone`).
const PREFER: &str = "odata.maxpagesize=100, outlook.body-content-type=\"text\"";

pub struct MsGraph {
    http: Http,
    base: String,
}

impl MsGraph {
    pub fn new(http: Http) -> MsGraph {
        MsGraph::with_base(http, GRAPH_BASE)
    }

    /// For tests: a different base URL.
    pub fn with_base(http: Http, base: &str) -> MsGraph {
        MsGraph {
            http,
            base: base.trim_end_matches('/').to_owned(),
        }
    }

    fn get(&self, url: &str, token: &str) -> Result<Value, ProviderError> {
        Ok(self
            .http
            .request(Method::Get, url, token, &[("Prefer", PREFER)], None)?
            .body)
    }

    /// Follows `@odata.nextLink` pages; returns all items and the final page.
    fn get_pages(&self, first: &str, token: &str) -> Result<(Vec<Value>, Value), ProviderError> {
        let mut url = first.to_owned();
        let mut items = Vec::new();
        loop {
            let body = self.get(&url, token)?;
            if let Some(values) = body.get("value").and_then(Value::as_array) {
                items.extend(values.iter().cloned());
            }
            match body.get("@odata.nextLink").and_then(Value::as_str) {
                Some(next) => url = next.to_owned(),
                None => return Ok((items, body)),
            }
        }
    }

    fn calendar_url(&self, calendar: &Calendar, tail: &str) -> String {
        format!(
            "{}/me/calendars/{}/{tail}",
            self.base,
            percent_encode(&calendar.remote_id)
        )
    }
}

fn range_query(start: Date, end: Date) -> String {
    format!("startDateTime={start}T00:00:00Z&endDateTime={end}T00:00:00Z")
}

/// Fallback colors for the Graph `color` enum when `hexColor` is empty.
pub fn enum_color(name: &str) -> &'static str {
    match name {
        "lightBlue" => "#a6d1f5",
        "lightGreen" => "#87d28e",
        "lightOrange" => "#fcab73",
        "lightGray" => "#c0c0c0",
        "lightYellow" => "#f5e56b",
        "lightTeal" => "#80d8d0",
        "lightPink" => "#f4a6c9",
        "lightBrown" => "#c8a687",
        "lightRed" => "#f38b8b",
        _ => "#0078d4",
    }
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn map_calendar(value: &Value) -> Option<NewCalendar> {
    let hex = str_at(value, "/hexColor").filter(|h| h.len() == 7 && h.starts_with('#'));
    Some(NewCalendar {
        remote_id: str_at(value, "/id")?.to_owned(),
        name: str_at(value, "/name").unwrap_or("Calendar").to_owned(),
        provider_color: hex
            .map(str::to_lowercase)
            .unwrap_or_else(|| enum_color(str_at(value, "/color").unwrap_or("auto")).to_owned()),
        writable: value
            .get("canEdit")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        default_reminders: None,
    })
}

fn map_response(text: Option<&str>) -> Response {
    match text {
        Some("organizer") => Response::Organizer,
        Some("accepted") => Response::Accepted,
        Some("declined") => Response::Declined,
        Some("tentativelyAccepted") => Response::Tentative,
        Some("notResponded") => Response::NeedsAction,
        _ => Response::None,
    }
}

/// Parses a Graph `dateTimeTimeZone`.
fn parse_time(value: &Value, all_day: bool) -> Option<EventTime> {
    let text = str_at(value, "/dateTime")?;
    let datetime: DateTime = text.parse().ok()?;
    if all_day {
        return Some(EventTime::Date(datetime.date()));
    }
    let tz = str_at(value, "/timeZone")
        .and_then(|name| TimeZone::get(name).ok())
        .unwrap_or(TimeZone::UTC);
    tz.to_timestamp(datetime).ok().map(EventTime::At)
}

/// Maps a Graph event; `None` if it lacks the required fields.
pub fn map_event(value: &Value) -> Option<RemoteEvent> {
    let remote_id = str_at(value, "/id")?.to_owned();
    let all_day = value
        .get("isAllDay")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kind = match str_at(value, "/type") {
        Some("occurrence") => EventKind::Occurrence,
        Some("exception") => EventKind::Exception,
        Some("seriesMaster") => EventKind::Master,
        _ => EventKind::Single,
    };
    let start = parse_time(value.get("start")?, all_day)?;
    let end = parse_time(value.get("end")?, all_day)?;
    let organizer = str_at(value, "/organizer/emailAddress/address").map(str::to_owned);
    let reminder_minutes = match value.get("isReminderOn").and_then(Value::as_bool) {
        Some(true) => Some(vec![
            value
                .get("reminderMinutesBeforeStart")
                .and_then(Value::as_i64)
                .unwrap_or(15),
        ]),
        Some(false) => Some(Vec::new()),
        None => None,
    };
    let attendees = value
        .get("attendees")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    let email = str_at(a, "/emailAddress/address")?.to_owned();
                    let is_organizer = organizer
                        .as_deref()
                        .is_some_and(|o| o.eq_ignore_ascii_case(&email));
                    Some(Attendee {
                        name: str_at(a, "/emailAddress/name").map(str::to_owned),
                        response: map_response(str_at(a, "/status/response")),
                        is_self: false,
                        is_organizer,
                        email,
                    })
                })
                .filter(|a| a.email.contains('@'))
                .collect()
        })
        .unwrap_or_default();
    let event = NewEvent {
        remote_id: Some(remote_id),
        kind,
        series_remote_id: str_at(value, "/seriesMasterId").map(str::to_owned),
        original_start: str_at(value, "/originalStart")
            .and_then(|t| t.parse::<Timestamp>().ok())
            .map(EventTime::At),
        title: str_at(value, "/subject").unwrap_or("").to_owned(),
        all_day,
        start,
        end,
        time_zone: str_at(value, "/originalStartTimeZone")
            .filter(|name| TimeZone::get(name).is_ok())
            .map(str::to_owned),
        location: str_at(value, "/location/displayName")
            .unwrap_or("")
            .to_owned(),
        description: str_at(value, "/body/content")
            .or_else(|| str_at(value, "/bodyPreview"))
            .unwrap_or("")
            .to_owned(),
        recurrence: (kind == EventKind::Master)
            .then(|| value.get("recurrence").map(Value::to_string))
            .flatten(),
        organizer_email: organizer,
        my_response: map_response(str_at(value, "/responseStatus/response")),
        reminder_minutes,
        etag: str_at(value, "/@odata.etag").map(str::to_owned),
        sync_state: astro_core::model::EventSyncState::Synced,
    };
    Some(RemoteEvent { event, attendees })
}

pub use super::in_window;

/// A Graph `dateTimeTimeZone` in the event's own zone (IANA names are accepted).
fn graph_time(time: &EventTime, tz: &TimeZone, zone_name: &str) -> Value {
    let local = match time {
        EventTime::At(ts) => ts
            .to_zoned_datetime(tz.clone())
            .datetime()
            .strftime("%Y-%m-%dT%H:%M:%S")
            .to_string(),
        EventTime::Date(day) => format!("{day}T00:00:00"),
    };
    json!({ "dateTime": local, "timeZone": zone_name })
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "monday",
        Weekday::Tuesday => "tuesday",
        Weekday::Wednesday => "wednesday",
        Weekday::Thursday => "thursday",
        Weekday::Friday => "friday",
        Weekday::Saturday => "saturday",
        Weekday::Sunday => "sunday",
    }
}

/// A Graph `patternedRecurrence` for the dialog's choices, from the first day on.
fn recurrence_for(repeat: Repeat, first: Date) -> Value {
    let pattern = match repeat {
        Repeat::Daily => json!({ "type": "daily", "interval": 1 }),
        Repeat::Weekly => json!({
            "type": "weekly", "interval": 1, "daysOfWeek": [weekday_name(first.weekday())]
        }),
        Repeat::Monthly => json!({
            "type": "absoluteMonthly", "interval": 1, "dayOfMonth": first.day()
        }),
        Repeat::Yearly => json!({
            "type": "absoluteYearly", "interval": 1, "dayOfMonth": first.day(),
            "month": first.month()
        }),
    };
    json!({ "pattern": pattern, "range": { "type": "noEnd", "startDate": first.to_string() } })
}

/// The fields of a draft as a Graph event body, with `start`/`end` given separately.
fn event_body(draft: &EventDraft, start: &EventTime, end: &EventTime) -> Value {
    let tz = draft_zone(draft);
    let zone_name = draft.time_zone.as_deref().unwrap_or("UTC");
    json!({
        "subject": draft.title,
        "isAllDay": draft.all_day,
        "start": graph_time(start, &tz, zone_name),
        "end": graph_time(end, &tz, zone_name),
        "location": { "displayName": draft.location },
        "body": { "contentType": "text", "content": draft.description },
    })
}

/// The full attendee list (FR-020); known names are kept.
fn attendees_body(draft: &EventDraft, known: &[Attendee]) -> Value {
    Value::Array(
        draft
            .attendees
            .iter()
            .map(|email| {
                let mut address = json!({ "address": email });
                if let Some(name) = known
                    .iter()
                    .find(|a| a.email.eq_ignore_ascii_case(email))
                    .and_then(|a| a.name.clone())
                {
                    address["name"] = Value::String(name);
                }
                json!({ "emailAddress": address, "type": "required" })
            })
            .collect(),
    )
}

impl MsGraph {
    fn send(
        &self,
        method: Method,
        url: &str,
        token: &str,
        body: Option<&Value>,
    ) -> Result<Value, ProviderError> {
        Ok(self.http.request(method, url, token, &[], body)?.body)
    }

    fn event_url(&self, remote_id: &str) -> String {
        format!("{}/me/events/{}", self.base, percent_encode(remote_id))
    }

    fn create(
        &self,
        token: &str,
        calendar: &Calendar,
        body: &Value,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let created = self.send(
            Method::Post,
            &self.calendar_url(calendar, "events"),
            token,
            Some(body),
        )?;
        Ok(map_event(&created))
    }

    /// The master's recurrence and the day the split occurrence falls on, or `None` when the
    /// occurrence is the series' first day (then "following" covers the whole series).
    fn split_point(target: &Target) -> Result<Option<(Value, Date)>, ProviderError> {
        let master = target.master()?;
        let recurrence: Value = master
            .recurrence
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or_else(|| ProviderError::Other("the series has no recurrence".into()))?;
        let zone = event_zone(&target.event);
        let split = day_of(&target.event.series_position(), &zone);
        let first = recurrence
            .pointer("/range/startDate")
            .and_then(Value::as_str)
            .and_then(|d| d.parse::<Date>().ok())
            .unwrap_or_else(|| day_of(&master.start, &zone));
        Ok((split > first).then_some((recurrence, split)))
    }

    /// Ends the series on the day before `split` (inclusive `endDate`).
    fn end_series(
        &self,
        token: &str,
        target: &Target,
        recurrence: &Value,
        split: Date,
    ) -> Result<(), ProviderError> {
        let mut ended = recurrence.clone();
        let last = split.yesterday().unwrap_or(split);
        ended["range"]["type"] = json!("endDate");
        ended["range"]["endDate"] = json!(last.to_string());
        self.send(
            Method::Patch,
            &self.event_url(target.master_id()?),
            token,
            Some(&json!({ "recurrence": ended })),
        )?;
        Ok(())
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
            ChangeScope::Following => match Self::split_point(target)? {
                Some((recurrence, split)) => {
                    self.end_series(token, target, &recurrence, split)?;
                    let mut next = recurrence.clone();
                    let range = next["range"].as_object_mut();
                    if let Some(range) = range {
                        if range.get("type").and_then(Value::as_str) != Some("endDate") {
                            range.insert("type".into(), json!("noEnd"));
                            range.remove("endDate");
                        }
                        range.remove("numberOfOccurrences");
                        range.insert(
                            "startDate".into(),
                            json!(day_of(&draft.start, &draft_zone(draft)).to_string()),
                        );
                    }
                    body["recurrence"] = next;
                    body["attendees"] = attendees_body(draft, &target.attendees);
                    return self.create(token, calendar, &body);
                }
                None => true,
            },
            ChangeScope::Series => true,
            ChangeScope::This | ChangeScope::None => false,
        };
        let url = if series {
            match target
                .master
                .as_ref()
                .and_then(|master| shifted_series_times(draft, &target.event, master))
            {
                Some((start, end)) => {
                    let shifted = event_body(draft, &start, &end);
                    body["start"] = shifted["start"].clone();
                    body["end"] = shifted["end"].clone();
                }
                None => {
                    let fields = body.as_object_mut().expect("an object");
                    fields.remove("start");
                    fields.remove("end");
                }
            }
            self.event_url(target.master_id()?)
        } else {
            self.event_url(own_id(target)?)
        };
        let updated = self.send(Method::Patch, &url, token, Some(&body))?;
        Ok(map_event(&updated))
    }

    fn delete(
        &self,
        token: &str,
        target: &Target,
        scope: ChangeScope,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let url = match scope {
            ChangeScope::Following => match Self::split_point(target)? {
                Some((recurrence, split)) => {
                    return self
                        .end_series(token, target, &recurrence, split)
                        .map(|()| None);
                }
                None => self.event_url(target.master_id()?),
            },
            ChangeScope::Series => self.event_url(target.master_id()?),
            ChangeScope::This | ChangeScope::None => self.event_url(own_id(target)?),
        };
        match self.send(Method::Delete, &url, token, None) {
            Ok(_) | Err(ProviderError::NotFound) => Ok(None),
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

impl Provider for MsGraph {
    fn list_calendars(&self, token: &str) -> Result<Vec<NewCalendar>, ProviderError> {
        let url = format!(
            "{}/me/calendars?$select=id,name,color,hexColor,canEdit&$top=100",
            self.base
        );
        let (items, _) = self.get_pages(&url, token)?;
        Ok(items.iter().filter_map(map_calendar).collect())
    }

    fn sync_events(
        &self,
        token: &str,
        calendar: &Calendar,
        window: Window,
        cursor: Option<&str>,
    ) -> Result<SyncBatch, ProviderError> {
        let first = match cursor {
            Some(link) => link.to_owned(),
            None => format!(
                "{}?{}",
                self.calendar_url(calendar, "calendarView/delta"),
                range_query(window.start, window.end)
            ),
        };
        let (items, last) = self.get_pages(&first, token)?;
        let mut batch = SyncBatch {
            full: cursor.is_none(),
            cursor: str_at(&last, "/@odata.deltaLink").map(str::to_owned),
            ..SyncBatch::default()
        };
        for item in &items {
            let Some(id) = str_at(item, "/id") else {
                continue;
            };
            if item.get("@removed").is_some() {
                batch.deletes.push(id.to_owned());
                continue;
            }
            match map_event(item) {
                Some(remote) if in_window(&remote.event, window) => batch.upserts.push(remote),
                // Moved out of the window: drop the local copy.
                Some(_) => batch.deletes.push(id.to_owned()),
                None => eprintln!("astro-daemon: skipped a Graph event without times: {id}"),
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
        let url = format!(
            "{}?{}",
            self.calendar_url(calendar, "calendarView"),
            range_query(start, end)
        );
        let (items, _) = self.get_pages(&url, token)?;
        Ok(items.iter().filter_map(map_event).collect())
    }

    fn get_event(
        &self,
        token: &str,
        _calendar: &Calendar,
        remote_id: &str,
    ) -> Result<Option<RemoteEvent>, ProviderError> {
        let url = format!("{}/me/events/{}", self.base, percent_encode(remote_id));
        match self.get(&url, token) {
            Ok(body) => Ok(map_event(&body)),
            Err(ProviderError::NotFound) => Ok(None),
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
                    body["recurrence"] =
                        recurrence_for(repeat, day_of(&draft.start, &draft_zone(draft)));
                }
                if !draft.attendees.is_empty() {
                    body["attendees"] = attendees_body(draft, &[]);
                }
                self.create(token, calendar, &body)
            }
            Write::Update {
                target,
                scope,
                draft,
            } => self.update(token, calendar, target, *scope, draft),
            Write::Delete { target, scope } => self.delete(token, target, *scope),
            Write::Respond {
                target, response, ..
            } => {
                let action = match response {
                    Response::Accepted => "accept",
                    Response::Declined => "decline",
                    Response::Tentative => "tentativelyAccept",
                    other => {
                        return Err(ProviderError::Other(format!("cannot answer {other}")));
                    }
                };
                let url = format!("{}/{action}", self.event_url(own_id(target)?));
                self.send(
                    Method::Post,
                    &url,
                    token,
                    Some(&json!({ "sendResponse": true })),
                )?;
                Ok(None)
            }
        }
    }
}
