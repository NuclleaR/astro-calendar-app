# Contract: Provider Operations

The daemon talks to two external APIs through one internal `Provider` trait. This table is the
contract that the `mockito` tests and the fake provider follow (research R7, R8, R10, R14).
Base URLs: `https://graph.microsoft.com/v1.0` and `https://www.googleapis.com/calendar/v3`.

## Provider trait operations

| Operation | Microsoft Graph | Google Calendar |
|-----------|-----------------|-----------------|
| `list_calendars` | `GET /me/calendars` | `GET /users/me/calendarList` (full list) |
| `sync_events(cal, cursor?)` | `GET /me/calendars/{id}/calendarView/delta?startDateTime&endDateTime`, then the stored `deltaLink` | `GET /calendars/{id}/events?singleEvents=false&showDeleted=true` (+ `timeMin` initially, `syncToken` later) |
| `expand_series(cal, master)` | not needed (delta returns occurrences) | `GET /calendars/{id}/events/{masterId}/instances?timeMin&timeMax` |
| `fetch_range(cal, start, end)` | `GET /me/calendars/{id}/calendarView?startDateTime&endDateTime` | `GET /calendars/{id}/events?singleEvents=true&timeMin&timeMax` |
| `get_event(cal, id)` | `GET /me/events/{id}` | `GET /calendars/{cal}/events/{id}` |
| `create_event` | `POST /me/calendars/{id}/events` | `POST /calendars/{id}/events?sendUpdates=all` |
| `update(this)` | `PATCH /me/events/{occurrenceId}` | `PATCH /calendars/{cal}/events/{instanceId}?sendUpdates=all` with `If-Match` |
| `update(series)` | `PATCH /me/events/{seriesMasterId}` | `PATCH /calendars/{cal}/events/{masterId}?sendUpdates=all` with `If-Match` |
| `update(following)` | `PATCH` master `recurrence.range.endDate`, then `POST` new series | `PATCH` master with `UNTIL`, then `POST` new series |
| `delete(this)` | `DELETE /me/events/{occurrenceId}` | `PATCH` instance with `status: "cancelled"` |
| `delete(series)` | `DELETE /me/events/{seriesMasterId}` | `DELETE /calendars/{cal}/events/{masterId}?sendUpdates=all` |
| `delete(single)` | `DELETE /me/events/{id}` | `DELETE /calendars/{cal}/events/{id}?sendUpdates=all` |
| `respond(accept\|decline)` | `POST /me/events/{id}/accept` or `/decline` `{ "sendResponse": true }` | `PATCH /calendars/{cal}/events/{id}?sendUpdates=all` `{ "attendeesOmitted": true, "attendees": [self with responseStatus] }` |

Google writes use `PATCH` rather than `PUT` (plan.md Deviations, 2026-12-01): a `PUT` replaces the
whole event and would clear what the app does not store, such as reminder overrides or conference
data. `If-Match` works the same with `PATCH`.

## Error mapping

| Provider response | Trait error | Daemon action |
|-------------------|-------------|---------------|
| 401 after a token refresh; `invalid_grant` on refresh | `AuthExpired` | account `reauth_required` (FR-006) |
| consent errors (e.g. `AADSTS65001`, admin consent required) | `ConsentRequired` | account `consent_required`, explain admin approval |
| 403 on write (read-only calendar) | `Forbidden` | PendingChange `failed`, user informed |
| 404 / 410 on a calendar | `CalendarGone` | remove the calendar; its pending changes `failed` |
| Graph `syncStateNotFound`, 410; Google 410 | `CursorExpired` | full re-sync of that calendar |
| 412 | `PreconditionFailed` | fetch and compare (research R10) |
| 429; Google 403 `rateLimitExceeded`/`userRateLimitExceeded`; 5xx | `Retryable { retry_after? }` | honour `Retry-After` or back off; else retry next sync |
| network failure | `Offline` | keep queue; `SyncFinished { ok: false }` |

## Field mapping (normalised Event)

| Event field | Microsoft Graph | Google Calendar |
|-------------|-----------------|-----------------|
| title | `subject` | `summary` |
| start / end | `start` / `end` (`dateTime` UTC + `timeZone`), `isAllDay` | `start` / `end` (`dateTime` + `timeZone`, or `date`) |
| location | `location.displayName` | `location` |
| description | `body.content` (text) | `description` |
| kind | `type`: singleInstance / occurrence / exception / seriesMaster | `recurrence` present → master; `recurringEventId` listed on its own → exception; from `instances` → exception when time, length, title, place or notes differ from the master, else occurrence |
| series_remote_id | `seriesMasterId` | `recurringEventId` |
| original_start | `originalStart` | `originalStartTime` |
| organizer | `organizer.emailAddress` | `organizer.email` |
| my_response | `responseStatus.response` | own attendee (`self: true`) `responseStatus` |
| attendees | `attendees[].emailAddress`, `.status.response` | `attendees[].email`, `.responseStatus` |
| reminders | `isReminderOn`, `reminderMinutesBeforeStart` | `reminders.useDefault` / `overrides[method=popup]` + calendar `defaultReminders` |
| etag | `@odata.etag` | `etag` |
| cancelled | `@removed` in delta | `status: "cancelled"` |
