# Data Model: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Date**: 2026-11-30 | **Plan**: [plan.md](plan.md) | **Spec**: [spec.md](spec.md)

All data lives in one SQLite database per user (research R4, R15). Refresh tokens live in the
OS secret store, keyed by account id (R5). Timestamps are UTC instants unless stated otherwise.

## Account

One connected provider account (FR-001 to FR-007).

| Field | Type | Rules |
|-------|------|-------|
| id | integer PK | local |
| provider | enum `microsoft` \| `google` | required |
| kind | enum `work` \| `personal` \| null | Microsoft only, from the token's tenant |
| remote_user_id | text | unique with `provider`; prevents duplicate accounts |
| email | text | shown in the account list |
| display_name | text | |
| status | enum `active` \| `reauth_required` \| `consent_required` | FR-006 |
| status_detail | text \| null | the provider's reason, shown to the user |
| created_at | instant | |

- Disconnect (FR-007) deletes the account row, and the cascade removes its calendars, events,
  attendees, pending changes, conflicts, sync state and delivered reminders. The daemon also
  deletes the refresh token from the secret store.

## Calendar

| Field | Type | Rules |
|-------|------|-------|
| id | integer PK | |
| account_id | FK → Account | cascade delete |
| remote_id | text | unique with `account_id` |
| name | text | |
| provider_color | text `#rrggbb` | Google `backgroundColor`; Microsoft `hexColor` or the enum table (R7) |
| color_override | text `#rrggbb` \| null | FR-012; local only, never sent to the provider |
| visible | bool | default true; FR-011; hidden → no events in views, no reminders |
| writable | bool | from provider access role; false → no create/edit/delete (FR-015) |
| default_reminders | JSON \| null | Google `defaultReminders` (R11) |
| sync_cursor | text \| null | Microsoft delta link or Google syncToken |
| window_start, window_end | civil date | window the cursor covers (today ± 3 months) |

- The effective color is `color_override` if set, otherwise `provider_color`.

## Event

One item the views show: a single event, an occurrence of a series, or an exception.
Microsoft series masters and Google recurring masters are stored with `kind = master` and are
never drawn.

| Field | Type | Rules |
|-------|------|-------|
| id | integer PK | |
| calendar_id | FK → Calendar | cascade delete |
| remote_id | text \| null | null until the provider accepts a new event |
| kind | enum `single` \| `occurrence` \| `exception` \| `master` | |
| series_remote_id | text \| null | Microsoft `seriesMasterId` / Google `recurringEventId` |
| original_start | instant \| civil date \| null | identifies an occurrence even after it moves |
| title | text | may be empty |
| all_day | bool | |
| start, end | instant (timed) or civil date (all-day) | timed: `end >= start` (zero-length events exist in Outlook and Google); all-day: `end > start`, `end` is exclusive |
| time_zone | IANA name \| null | zone of a timed event; null for all-day |
| location, description | text | |
| recurrence | JSON \| null | `master` only: Graph `recurrence` object or Google `RRULE` lines |
| organizer_email | text \| null | |
| my_response | enum `none` \| `accepted` \| `declined` \| `tentative` \| `needs_action` \| `organizer` | |
| reminder_minutes | JSON list of integers \| null | effective popup reminders (R11) |
| etag | text \| null | provider version |
| sync_state | enum `synced` \| `pending` \| `conflict` | FR-032, FR-033 |

- Views show rows with `kind != master` whose calendar is visible and which intersect the shown
  period.
- Events outside the window are fetched on demand when the user opens such a period (IPC
  `FetchRange`, FR-030). They are stored like other events and pruned on the next daily window
  slide, unless a pending change targets them. Without a network, such a period shows "not
  available offline".

## Attendee

| Field | Type | Rules |
|-------|------|-------|
| event_id | FK → Event | cascade delete |
| email | text | required, unique with `event_id` |
| name | text \| null | |
| response | enum as `my_response` | |
| is_self | bool | the connected account's own entry |
| is_organizer | bool | |

## PendingChange

A change made in the app and not yet accepted by the provider (FR-018, FR-031). All edits, online
or offline, go through this queue.

| Field | Type | Rules |
|-------|------|-------|
| id | integer PK | the order of sending (FR-031) |
| account_id | FK → Account | cascade delete |
| event_id | FK → Event | the local row it changes |
| op | enum `create` \| `update` \| `delete` \| `respond` | |
| scope | enum `none` \| `this` \| `following` \| `series` | recurring edits (FR-017) |
| payload | JSON | the new field values or the response |
| base_snapshot | JSON \| null | the event as last synced; null for `create` |
| base_etag | text \| null | |
| state | enum `queued` \| `sending` \| `conflict` \| `failed` | |
| error | text \| null | for `failed` |
| created_at | instant | |

### State transitions

```text
queued ──send──▶ sending ──accepted──▶ (row deleted; Event.sync_state = synced)
   ▲                │
   │                ├──remote differs from base──▶ conflict ──"keep mine"──▶ queued (rebased)
   │                │                                  └──"keep theirs"─▶ (row deleted)
   │                ├──network error / 429 / 5xx──▶ queued (retry next sync)
   │                └──permanent error (calendar gone, read-only, 403)──▶ failed (user informed)
   └──────── app or computer restart keeps every non-deleted row
```

- `Event.sync_state` is `pending` while any queued/sending change targets it, `conflict` while a
  conflict exists, and `synced` otherwise.
- `following` and `series` scopes on a series with later exceptions need confirmation in the app
  before the change is queued (FR-037).
- A `create` of a recurring event inserts one `Event` row (`kind = single`, the first
  occurrence) until the provider accepts it (FR-038). The next sync then replaces it with the
  master and its occurrences.

## Conflict

| Field | Type | Rules |
|-------|------|-------|
| pending_change_id | FK → PendingChange, unique | cascade delete |
| remote_snapshot | JSON \| null | the provider's current version; null if it was deleted there |
| remote_etag | text \| null | |
| detected_at | instant | |

- Nothing is overwritten or dropped until the user chooses (FR-033).

## SyncState

One row per account (FR-027).

| Field | Type |
|-------|------|
| account_id | FK → Account, PK |
| last_attempt_at | instant \| null |
| last_success_at | instant \| null |
| last_error | text \| null |
| in_progress | bool |

## DeliveredReminder

| Field | Type | Rules |
|-------|------|-------|
| event_id | FK → Event | cascade delete |
| fire_at | instant | unique with `event_id`; each reminder fires once (FR-036) |

- Rows older than the window are pruned on the daily window slide.

## Setting

Key/value pairs:

- `sync_interval_minutes`: positive integer, default 15 (FR-023).
- `last_reminder_scan_at`: instant (FR-036).
- `language`: `en` | `uk`; absent means "from the system" (FR-040).
- `time_format`: `h12` | `h24`; absent means "by language": `uk` → `h24`, `en` → `h12` (FR-041).
- `week_start`: weekday name (`monday` … `sunday`), default `monday` (FR-041).
- `last_view`: `day` | `week` | `month` | `agenda`; absent on the first start, which opens the
  week view (FR-042).

## Validation rules (from the spec)

- Timed events: `end >= start`. All-day events: whole days with `end > start`.
- Create/edit/delete is rejected for calendars with `writable = false` (FR-015).
- Deletion needs confirmation in the app (FR-016).
- `sync_interval_minutes` is a positive integer.
- Attendee emails must contain `@`; the provider validates the rest.
