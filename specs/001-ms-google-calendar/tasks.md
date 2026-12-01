---

description: "Task list for the V1 Linux desktop calendar with Microsoft and Google accounts"
---

# Tasks: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Input**: Design documents from `specs/001-ms-google-calendar/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/ipc.md,
contracts/providers.md, quickstart.md

**Tests**: Required. The constitution (Principle I, NON-NEGOTIABLE) demands test-first. Every
test task comes before the implementation task it covers, and its tests must fail before the
implementation starts.

**Organization**: Tasks are grouped by user story so each story can be built and checked on its
own.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: The user story the task belongs to (US1 … US6)
- Paths follow the workspace layout in plan.md: `crates/core`, `crates/daemon`, `crates/app`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Workspace, crates and CI. Only crates approved in plan.md Technical Context.

- [x] T001 Create the workspace manifest `Cargo.toml` with members `crates/core`, `crates/daemon`, `crates/app`, `edition = "2024"`, `rust-version = "1.92"`, and `[workspace.dependencies]` for exactly the crates in plan.md Technical Context
- [x] T002 [P] Create `crates/core/Cargo.toml` (package `astro-core`; deps `rusqlite` with `bundled`, `jiff`, `serde` with `derive`, `serde_json`, `interprocess`) and an empty `crates/core/src/lib.rs`
- [x] T003 [P] Create `crates/daemon/Cargo.toml` (package `astro-daemon`; deps `astro-core`, `ureq` 3, `ring` at the version `ureq` already resolves, `keyring-core` with target-specific stores — Linux `dbus-secret-service-keyring-store`, macOS `apple-native-keyring-store`, Windows `windows-native-keyring-store` —, `notify-rust` with `default-features = false, features = ["d"]` on Linux and defaults elsewhere, `open`, `jiff`, `serde`, `serde_json`; dev-dep `mockito`) and a stub `crates/daemon/src/main.rs`
- [x] T004 [P] Create `crates/app/Cargo.toml` (package `astro-calendar`; deps `astro-core`, `gpui-kit` 0.11, `jiff`; dev-dep `gpui-kit` with feature `test-support`) and `crates/app/src/main.rs` that opens one empty window
- [x] T005 [P] Create `.gitignore` with `/target`
- [x] T006 [P] Create `.github/workflows/ci.yml` (research R14):
  - ubuntu-latest installs the GPUI build packages and `mesa-vulkan-drivers`, then runs `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` and `cargo test --workspace`.
  - macos-latest and windows-latest run `cargo build --workspace --release` and `cargo test -p astro-core -p astro-daemon`. Paused by the owner on 2026-12-01: the workflow has the Linux job only, and it runs only when started by hand until the owner approves a release (plan.md Deviations).
  - All jobs read `ASTRO_MS_CLIENT_ID`, `ASTRO_GOOGLE_CLIENT_ID` and `ASTRO_GOOGLE_CLIENT_SECRET` from repository secrets and upload the release binaries as artifacts.
- [ ] T007 Build the workspace on the reference environment (Arch Linux + KDE Plasma 6), confirm the package list, and update `specs/001-ms-google-calendar/quickstart.md` §1 with it

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Store, domain types, IPC, daemon loop, HTTP, OAuth, secrets, sync engine and the
app ↔ daemon link. Every user story needs them.

**⚠️ CRITICAL**: No user story work can begin until this phase is complete.

### Core

- [x] T008 [P] Write failing tests for the per-OS data and config directories (research R15) in `crates/core/tests/paths.rs`
- [x] T009 Implement `crates/core/src/paths.rs` until T008 passes
- [x] T010 [P] Write failing schema tests in `crates/core/tests/store_schema.rs`:
  - A fresh database has every table in data-model.md.
  - `PRAGMA user_version` equals the latest migration, and WAL mode and foreign keys are on.
  - Reopening keeps the data.
  - Deleting an Account cascades to every dependent row (data-model.md Account, `Calendar.account_id`, `Event.calendar_id`, `Attendee.event_id`, `PendingChange.account_id`, `Conflict.pending_change_id`, `SyncState.account_id`, `DeliveredReminder.event_id`).
  - The unique keys hold: `Account.remote_user_id` with `Account.provider`, `Calendar.remote_id` with `Calendar.account_id`, `Attendee.email` with `Attendee.event_id`, `Conflict.pending_change_id`, and `DeliveredReminder.fire_at` with `DeliveredReminder.event_id` (data-model.md).
- [x] T011 Implement `crates/core/src/store/mod.rs` (open with WAL, `busy_timeout`, `foreign_keys = ON`) and `crates/core/src/store/schema.rs` (hand-rolled migrations on `user_version`) for every entity in data-model.md until T010 passes
- [x] T012 [P] Write failing domain-type tests in `crates/core/tests/model.rs`:
  - Every enum round-trips as a string: data-model.md `Account.provider`, `Account.kind`, `Account.status`, `Event.kind`, `Event.my_response`, `Attendee.response`, `Event.sync_state`, `PendingChange.op`, `PendingChange.scope`, `PendingChange.state`.
  - Validation rules hold for data-model.md `Event.start`/`Event.end` (timed and all-day), `Event.time_zone`, `Attendee.email`, `Calendar.provider_color` and `Calendar.color_override`.
  - The effective-color rule in data-model.md Calendar holds.
- [x] T013 Implement `crates/core/src/model.rs` until T012 passes
- [x] T014 [P] Write failing query tests in `crates/core/tests/store_queries.rs`:
  - The events of a period come from visible calendars only and never include data-model.md `Event.kind` = `master`.
  - Data-model.md `Setting.sync_interval_minutes` defaults to 15 and rejects non-positive values.
  - Data-model.md SyncState reads and writes.
- [x] T015 Implement `crates/core/src/store/queries.rs` until T014 passes
- [x] T016 [P] Write failing IPC tests in `crates/core/tests/ipc.rs`:
  - Every command and event in contracts/ipc.md round-trips as JSON.
  - An unknown `type` is skipped.
  - A local-socket server and client on the current OS exchange `Hello`/`Welcome`.
- [x] T017 Implement `crates/core/src/ipc.rs` (message types, newline framing, `interprocess` local-socket helpers, per-user socket name) until T016 passes

### Daemon

- [x] T018 [P] Write failing tests in `crates/daemon/tests/scheduler.rs`:
  - The wait timeout is the earlier of the next sync and the next reminder.
  - `SyncNow` wakes the loop at once.
  - A second `SyncNow` during a sync is folded into it.
  - A second daemon instance fails to take the lock (std `File::try_lock`).
- [x] T019 Implement `crates/daemon/src/scheduler.rs` and `crates/daemon/src/main.rs` (single-instance lock in the data directory, IPC accept thread, scheduler loop on `mpsc::recv_timeout`, logging to stderr) until T018 passes
- [x] T020 [P] Write failing tests in `crates/daemon/tests/http.rs` against `mockito`:
  - JSON GET/POST/PATCH/PUT/DELETE helpers work.
  - 401, 403, 404, 410, 412, 429 (with and without `Retry-After`), 5xx and network failure map to the error kinds in contracts/providers.md "Error mapping".
- [x] T021 Implement `crates/daemon/src/http.rs` (one `ureq` agent, bearer auth, error mapping) and the `Provider` trait with `ProviderError` in `crates/daemon/src/provider/mod.rs` per contracts/providers.md until T020 passes
- [x] T022 [P] Write failing OAuth tests in `crates/daemon/tests/oauth.rs`:
  - The PKCE S256 challenge matches the RFC 7636 Appendix B vector.
  - Base64url and percent-encoding are correct.
  - The authorize URL carries `client_id`, `redirect_uri=http://127.0.0.1:<port>`, `code_challenge_method=S256`, `state` and the scopes.
  - The loopback listener binds only 127.0.0.1, accepts one redirect, rejects a wrong `state` and returns the `code`.
  - Code exchange and refresh work against `mockito`, and a rotated refresh token is returned for storage.
  - `invalid_grant` maps to `AuthExpired`.
- [x] T023 Implement `crates/daemon/src/oauth.rs` (research R6; `ring` for SHA-256 and random bytes, std `TcpListener`, `open` for the browser, client IDs from `option_env!`) until T022 passes
- [x] T024 [P] Write failing tests in `crates/daemon/tests/secrets.rs` with an in-memory `SecretStore`:
  - Save, load, replace and delete a refresh token keyed by data-model.md `Account.id`.
  - A store failure maps to a retryable error (research R5).
- [x] T025 Implement `crates/daemon/src/secrets.rs` (`SecretStore` trait plus the `keyring-core` implementation with the per-OS store) until T024 passes
- [x] T026 [P] Create the scripted fake provider in `crates/daemon/tests/support/fake_provider.rs` that implements the `Provider` trait
- [x] T027 [P] Write failing sync-engine tests in `crates/daemon/tests/sync_engine.rs` with the fake provider:
  - The window is today − 3 months to today + 3 months (data-model.md `Calendar.window_start`, `Calendar.window_end`).
  - A stored data-model.md `Calendar.sync_cursor` is reused, and the first sync of a new local day re-initialises it.
  - Upserts and deletes reach the store; `CursorExpired` triggers a full re-sync.
  - Data-model.md `SyncState.in_progress`, `SyncState.last_success_at` and `SyncState.last_error` update.
  - `Offline` keeps the data and emits `SyncFinished { ok: false }`.
  - Each write transaction emits `DataChanged`.
- [x] T028 Implement the pull side of `crates/daemon/src/sync.rs` (one worker thread per account, sequential requests inside an account) until T027 passes

### App

- [x] T029 [P] Write failing tests in `crates/app/tests/daemon_link.rs`:
  - The daemon binary path resolves next to the app executable.
  - The link reconnects after a daemon restart.
  - `DataChanged` triggers a store re-read.
- [x] T030 Implement `crates/app/src/daemon_link.rs` and wire it into `crates/app/src/main.rs` (connect, start the daemon when the socket is missing, forward events to the UI) until T029 passes

**Checkpoint**: Foundation ready. User story work can begin.

---

## Phase 3: User Story 1 - See Microsoft calendars (Priority: P1) 🎯 MVP

**Goal**: Connect several Microsoft accounts (work and personal) and see their events in day,
week, month and agenda views, with per-calendar visibility.

**Independent Test**: Connect a Microsoft 365 work account and an Outlook.com account. Compare
all four views with Outlook (quickstart.md rows 1–3).

### Tests for User Story 1 ⚠️ write first, make them fail

- [x] T031 [P] [US1] Write failing Graph client tests in `crates/daemon/tests/msgraph.rs` against `mockito`:
  - `list_calendars` maps the name, `canEdit` to data-model.md `Calendar.writable`, and `hexColor` or the `color` enum table to `Calendar.provider_color`.
  - `sync_events` follows `@odata.nextLink` to `@odata.deltaLink` and stores it as `Calendar.sync_cursor`.
  - `@removed` deletes; items outside the window are ignored; `syncStateNotFound` and 410 map to `CursorExpired`.
  - `type` maps to `Event.kind`, `seriesMasterId` to `Event.series_remote_id`, and `originalStart` to `Event.original_start`.
  - UTC times and `isAllDay` map to `Event.start`, `Event.end`, `Event.all_day` and `Event.time_zone`.
  - `isReminderOn` + `reminderMinutesBeforeStart` map to `Event.reminder_minutes`, `responseStatus` to `Event.my_response`, and `@odata.etag` to `Event.etag`.
  - `fetch_range` uses `calendarView` (contracts/providers.md).
- [x] T032 [P] [US1] Write failing Microsoft account tests in `crates/daemon/tests/accounts_msgraph.rs`:
  - After OAuth, `GET /me` creates an Account with data-model.md `Account.provider` = `microsoft`, `Account.remote_user_id`, `Account.email` and `Account.display_name`.
  - `Account.kind` comes from the token tenant: the consumer tenant gives `personal`, any other gives `work`.
  - Reconnecting the same user updates the row instead of adding one.
  - A consent error (`AADSTS65001` or admin consent required) gives `AccountError { reason: consent_required }` and no Account row.
  - `invalid_grant` sets `Account.status` = `reauth_required`.
- [x] T033 [P] [US1] Write failing layout tests in `crates/app/tests/layout.rs`:
  - Overlapping timed events get side-by-side columns.
  - All-day and multi-day events go to the all-day row in week/day and span cells in month.
  - The agenda groups events by local date and lists only days with events (FR-039).
  - Weeks and month grids start on data-model.md `Setting.week_start` (FR-041).
  - UTC instants convert to the computer's time zone.
  - Hidden calendars and masters are absent (FR-011, FR-013).
- [x] T034 [P] [US1] Write failing view tests in `crates/app/tests/views.rs` with gpui-kit `test-support`:
  - The user can switch between day, week, month and agenda.
  - Previous, next and today navigation works (FR-010); in the agenda they move by a month (FR-039).
  - Hiding a calendar removes its events from every view and persists after the store reopens (data-model.md `Calendar.visible`).
  - The app opens in data-model.md `Setting.last_view` (FR-042).
- [x] T094 [P] [US1] Write failing UI-settings tests in `crates/core/tests/ui_settings.rs`: defaults, round-trips and rejected values for data-model.md `Setting.language`, `Setting.time_format`, `Setting.week_start` and `Setting.last_view`
- [x] T096 [P] [US1] Write failing i18n tests in `crates/app/tests/i18n.rs`:
  - A system locale `uk` or `uk-*` gives Ukrainian; any other gives English (FR-040).
  - data-model.md `Setting.language` overrides the system language.
  - data-model.md `Setting.time_format` overrides the per-language default (FR-041).
  - Every key in `crates/app/locales/app.yml` has `en` and `uk` texts.
- [x] T099 [P] [US1] Write failing theme tests in `crates/app/tests/views.rs` (FR-043): the app takes the window's light or dark appearance at start, and switches when the system appearance changes

### Implementation for User Story 1

- [ ] T035 [US1] Verify `GET /me/calendars/{id}/calendarView/delta` on v1.0 with a real Microsoft account (research R7 risk). Record the result in `specs/001-ms-google-calendar/research.md` R7. If the path is not supported, use the full `calendarView` fallback in T036.
- [x] T036 [US1] Implement `crates/daemon/src/provider/msgraph.rs` (`list_calendars`, `sync_events`, `get_event`, `fetch_range`, color enum table) until T031 passes
- [x] T037 [US1] Implement Microsoft sign-in in `crates/daemon/src/accounts.rs` (handles `ConnectAccount`/`ReconnectAccount`, stores the refresh token, starts the first sync of the new account) until T032 passes
- [x] T038 [US1] Implement the `FetchRange` command in `crates/daemon/src/sync.rs` (FR-030). The next daily slide prunes the fetched events unless a PendingChange targets them.
- [x] T039 [US1] Implement `crates/app/src/layout.rs` until T033 passes
- [x] T040 [P] [US1] Implement the week and day time grid as an own component in `crates/app/src/views/time_grid.rs` (research R1; Aviary as reference)
- [x] T041 [P] [US1] Implement the month grid in `crates/app/src/views/month.rs`
- [x] T042 [P] [US1] Implement the endless agenda list with gpui-kit `VirtualList` in `crates/app/src/views/agenda.rs` (FR-039: loads more days while scrolling in both directions, `FetchRange` beyond the window)
- [x] T043 [US1] Implement the toolbar (view switch, previous/next/today, `FetchRange` when the period leaves the window) in `crates/app/src/views/toolbar.rs` and the main window layout in `crates/app/src/views/mod.rs` until T034 passes
- [x] T044 [US1] Implement the calendar sidebar in `crates/app/src/views/calendars.rs`:
  - per-calendar visibility switches;
  - effective colors from data-model.md `Calendar.visible`, `Calendar.provider_color` and `Calendar.color_override`;
  - `SettingsChanged` after each change.
- [x] T045 [US1] Implement the accounts panel in `crates/app/src/views/accounts.rs`:
  - It lists accounts with data-model.md `Account.status`.
  - "Connect Microsoft" sends `ConnectAccount`.
  - `AccountError { consent_required }` explains that an administrator must approve the app (spec US1 scenario 3).
  - `reauth_required` offers "Reconnect" (FR-006).
- [x] T095 [US1] Implement the UI settings in `crates/core/src/store/queries.rs` until T094 passes
- [x] T097 [US1] Implement `crates/app/src/i18n.rs` and `crates/app/locales/app.yml` (`rust-i18n`, `sys-locale`, Ukrainian texts for gpui-component through `extend!`) until T096 passes
- [x] T098 [US1] Add language, 12/24-hour time and first-day-of-week controls to `crates/app/src/views/settings.rs`, and store data-model.md `Setting.last_view` on each view switch (FR-040 … FR-042)
- [x] T100 [US1] Follow the system appearance in `crates/app/src/views/mod.rs` (gpui-component `Theme::sync_system_appearance` at start and on each window appearance change) until T099 passes

**Checkpoint**: US1 works on its own. This is the MVP.

---

## Phase 4: User Story 2 - Add Google calendars (Priority: P2)

**Goal**: Several Google accounts next to the Microsoft ones, provider colors with an in-app
override, and account disconnect.

**Independent Test**: With a Microsoft account connected, connect two Google accounts, override
one color, disconnect one account (quickstart.md rows 4–6).

### Tests for User Story 2 ⚠️ write first, make them fail

- [x] T046 [P] [US2] Write failing Google client tests in `crates/daemon/tests/google.rs` against `mockito`:
  - calendarList is read in full on every sync (changed from "its own syncToken", see plan.md Deviations).
  - `backgroundColor` maps to data-model.md `Calendar.provider_color`, `accessRole` writer/owner to `Calendar.writable`, and `defaultReminders` to `Calendar.default_reminders`.
  - The initial `events.list` sends `timeMin`, `singleEvents=false` and `showDeleted=true`. Later requests send `syncToken` and never `timeMin` or `timeMax`.
  - `nextSyncToken` from the last page becomes `Calendar.sync_cursor`; 410 maps to `CursorExpired`.
  - `status=cancelled` deletes an event or hides an occurrence.
  - Each recurring master triggers `events.instances` with the window bounds.
  - Popup overrides or calendar defaults map to `Event.reminder_minutes`; email reminders are ignored.
  - The remaining fields map per contracts/providers.md.
- [x] T047 [P] [US2] Write failing Google account tests in `crates/daemon/tests/accounts_google.rs`:
  - OAuth requests the four scopes from research R6.
  - The ID token email fills data-model.md `Account.email` and `Account.remote_user_id`.
  - A missing calendar scope gives `AccountError { reason: missing_scopes }`.
  - `Account.kind` stays null.
- [x] T048 [P] [US2] Write failing disconnect tests in `crates/daemon/tests/disconnect.rs` (FR-007):
  - `DisconnectAccount` removes the Account and all dependent rows (data-model.md Account cascade).
  - It deletes the refresh token and emits `AccountRemoved`.
  - Other accounts stay untouched.
- [x] T049 [P] [US2] Write failing color tests in `crates/core/tests/colors.rs` (FR-012):
  - Data-model.md `Calendar.color_override` persists across reopen.
  - Clearing it falls back to `Calendar.provider_color`.
  - A color change creates no PendingChange.

### Implementation for User Story 2

- [x] T050 [US2] Implement `crates/daemon/src/provider/google.rs` (calendarList, events with syncToken, instances, `get_event`, `fetch_range`) until T046 passes. Add the daily refresh of recurring-master instances to `crates/daemon/src/sync.rs`.
- [x] T051 [US2] Add Google sign-in to `crates/daemon/src/accounts.rs` until T047 passes
- [x] T052 [US2] Implement `DisconnectAccount` in `crates/daemon/src/accounts.rs` until T048 passes
- [x] T053 [US2] Implement color override writes in `crates/core/src/store/queries.rs` until T049 passes, and a gpui-kit `ColorPicker` per calendar in `crates/app/src/views/calendars.rs`
- [x] T054 [US2] Add "Connect Google" and "Disconnect" (with confirmation) to `crates/app/src/views/accounts.rs`

**Checkpoint**: US1 and US2 work together and on their own.

---

## Phase 5: User Story 3 - Create, edit and delete events (Priority: P3)

**Goal**: Create, edit and delete single and recurring events in writable calendars, with three
scopes for recurring edits.

**Independent Test**: Create, edit and delete a single and a recurring event in a Microsoft and a
Google calendar; check Outlook and Google Calendar (quickstart.md rows 7–9).

### Tests for User Story 3 ⚠️ write first, make them fail

- [x] T055 [P] [US3] Write failing queue tests in `crates/core/tests/pending.rs`:
  - Enqueueing a create, update or delete writes a PendingChange with data-model.md `PendingChange.op`, `PendingChange.scope`, `PendingChange.payload`, `PendingChange.base_snapshot`, `PendingChange.base_etag` and `PendingChange.state` = `queued`.
  - `PendingChange.id` keeps the order.
  - The target gets `Event.sync_state` = `pending`, and a create inserts an Event with `Event.remote_id` null.
  - Writes to a calendar with `Calendar.writable` = false are rejected (FR-015).
- [x] T056 [P] [US3] Write failing FR-037 tests in `crates/core/tests/series.rs`: a "this and following" or "entire series" edit on a series with later `Event.kind` = `exception` rows (data-model.md) needs confirmation; without later exceptions it does not
- [x] T057 [P] [US3] Write failing Graph write tests in `crates/daemon/tests/edits_msgraph.rs` against `mockito`:
  - Every create/update/delete row of contracts/providers.md is covered.
  - The "following" split PATCHes `recurrence.range.endDate`, then POSTs the new series.
  - Writes send an IANA `timeZone`.
- [x] T058 [P] [US3] Write failing Google write tests in `crates/daemon/tests/edits_google.rs` against `mockito`:
  - Every create/update/delete row of contracts/providers.md is covered.
  - Updates send `If-Match` with the base etag and `sendUpdates=all`.
  - An instance is cancelled with `status: "cancelled"`.
  - The "following" split sets RRULE `UNTIL`, then inserts the new series.
- [x] T059 [P] [US3] Write failing send tests in `crates/daemon/tests/send_queue.rs` with the fake provider:
  - `ChangesQueued` sends at once (FR-018), in data-model.md `PendingChange.id` order.
  - An accepted change deletes its row, sets `Event.sync_state` = `synced`, and fills `Event.remote_id` and `Event.etag`.
  - A 403 on a read-only calendar and `CalendarGone` set `PendingChange.state` = `failed` with `PendingChange.error`.
  - Network errors keep the row `queued`.
- [x] T060 [P] [US3] Write failing view tests in `crates/app/tests/event_dialog.rs`:
  - The dialog has title, start, end, all-day, location, description and recurrence (FR-014).
  - Read-only calendars get no edit or delete actions (FR-015).
  - Delete asks first (FR-016).
  - Recurring edits and deletes offer three scopes (FR-017).
  - The FR-037 warning blocks the change until confirmed.

### Implementation for User Story 3

- [x] T061 [US3] Implement the enqueue API in `crates/core/src/store/pending.rs` until T055 passes
- [x] T062 [US3] Implement later-exception detection in `crates/core/src/series.rs` until T056 passes
- [ ] T063 [US3] Verify the Google "this and following" split (RRULE `UNTIL` + new series) and what happens to later exceptions with a real Google account (research R10); record the result in `specs/001-ms-google-calendar/research.md` R10
- [x] T064 [US3] Implement the write operations in `crates/daemon/src/provider/msgraph.rs` until T057 passes
- [x] T065 [US3] Implement the write operations in `crates/daemon/src/provider/google.rs` until T058 passes
- [x] T066 [US3] Implement the push side of `crates/daemon/src/sync.rs` (send queued changes in order on `ChangesQueued` and after each pull) until T059 passes
- [x] T067 [US3] Implement the event dialog and prompts until T060 passes:
  - `crates/app/src/views/event_dialog.rs` uses gpui-kit `DatePicker`, `TimeField`, `Input`, `Textarea`, `Select` (recurrence) and `Dialog`.
  - `crates/app/src/views/prompts.rs` holds the scope prompt and the delete confirmation.
  - The app writes through `crates/core/src/store/pending.rs` and sends `ChangesQueued`.

**Checkpoint**: US1–US3 work.

---

## Phase 6: User Story 4 - Handle invitations and attendees (Priority: P4)

**Goal**: Accept or decline invitations, invite attendees, and show organiser, attendees and own
response.

**Independent Test**: Accept and decline invitations in both providers; invite an attendee
(quickstart.md row 10).

### Tests for User Story 4 ⚠️ write first, make them fail

- [x] T068 [P] [US4] Write failing RSVP tests in `crates/daemon/tests/rsvp.rs` against `mockito`:
  - Graph uses `POST /me/events/{id}/accept` and `/decline` with `{"sendResponse": true}`.
  - Google uses `PATCH` with `attendeesOmitted: true`, only the `self` attendee, and `sendUpdates=all`.
  - Data-model.md `PendingChange.op` = `respond` updates `Event.my_response` after the provider accepts it.
- [x] T069 [P] [US4] Write failing attendee tests in `crates/daemon/tests/attendees.rs` against `mockito`:
  - Adding attendees sends the full list to both providers; Google adds `sendUpdates=all`.
  - The mapping fills data-model.md `Attendee.email`, `Attendee.name`, `Attendee.response`, `Attendee.is_self` and `Attendee.is_organizer`.
- [x] T070 [P] [US4] Write failing view tests in `crates/app/tests/event_details.rs`:
  - The details show the organiser, the attendees and the user's own response (FR-021).
  - Accept/Decline appear only for invitations, that is when data-model.md `Event.my_response` is not `organizer`.

### Implementation for User Story 4

- [x] T071 [US4] Implement `respond` in `crates/daemon/src/provider/msgraph.rs`, `crates/daemon/src/provider/google.rs` and the push path of `crates/daemon/src/sync.rs` until T068 passes
- [x] T072 [US4] Implement attendee mapping and writes in both provider files until T069 passes
- [x] T073 [US4] Implement the event details view with Accept/Decline in `crates/app/src/views/event_details.rs`, and the attendee field in `crates/app/src/views/event_dialog.rs`, until T070 passes

**Checkpoint**: US1–US4 work.

---

## Phase 7: User Story 5 - Background sync and reminders (Priority: P5)

**Goal**: The daemon starts at login with a tray icon (Linux) and lives exactly as long as it,
syncs at the configured interval, on window open and on Sync, shows sync status, and delivers
reminders including missed ones. Closing the window ends the window's process.

**Independent Test**: Close the window; change an event in Outlook; wait one interval; check a
reminder notification with the window closed; suspend over a reminder (quickstart.md rows 11–14).

### Tests for User Story 5 ⚠️ write first, make them fail

- [x] T074 [P] [US5] Write failing reminder tests in `crates/daemon/tests/reminders.rs`:
  - Fire times come from data-model.md `Event.reminder_minutes` and `Event.start`.
  - Events of calendars with `Calendar.visible` = false produce none (FR-029).
  - Each reminder fires once via DeliveredReminder (`DeliveredReminder.event_id` + `DeliveredReminder.fire_at`).
  - At start and on every wake, every undelivered reminder whose time has passed is shown, with no cut-off (FR-036).
  - `Setting.last_reminder_scan_at` advances.
- [x] T075 [P] [US5] Write failing scheduler tests in `crates/daemon/tests/scheduler.rs`:
  - The interval comes from data-model.md `Setting.sync_interval_minutes`.
  - `SettingsChanged` applies a new interval to the following syncs (FR-023).
  - The next reminder shortens the wait.
- [x] T076 [P] [US5] Write failing autostart tests in `crates/daemon/tests/autostart.rs` with a temporary `XDG_CONFIG_HOME` (research R13, Linux only):
  - When the file is missing, the daemon writes `autostart/astro-daemon.desktop` with its own path in `Exec`.
  - An existing file stays unchanged.
- [x] T077 [P] [US5] Write failing view tests in `crates/app/tests/sync_status.rs`:
  - Opening the window sends `SyncNow` (FR-025), and so does the Sync button (FR-026).
  - The status shows "in progress", the last success time and per-account errors from data-model.md `SyncState.in_progress`, `SyncState.last_success_at` and `SyncState.last_error` (FR-027).
  - The settings view writes `Setting.sync_interval_minutes` and sends `SettingsChanged`.
- [x] T101 [P] [US5] Write failing daemon lifetime tests in `crates/daemon/tests/lifecycle.rs` (FR-022, FR-044, research R17):
  - With a tray, the daemon keeps running after the last app disconnects.
  - Without a tray (macOS, Windows, or no `StatusNotifierWatcher`), it stops when the last app disconnects.
  - "Quit" sends `Quit` to every app, then stops the daemon.
  - "Open calendar" sends `ShowWindow` when an app is connected; otherwise it starts the app binary next to the daemon.
  - `ShowWindow` and `Quit` round-trip in `crates/core/tests/ipc.rs` (contracts/ipc.md).
- [x] T102 [P] [US5] Write failing tray tests in `crates/daemon/tests/tray.rs` (Linux, research R17):
  - The menu has "Open calendar" and "Quit" in the UI language (data-model.md `Setting.language`, else the system language) and maps them to the lifetime actions.
  - On a private session bus (the test starts `dbus-daemon`; skipped when it is missing), the item registers with a fake `org.kde.StatusNotifierWatcher` and menu clicks reach the actions.
- [x] T103 [P] [US5] Write failing app tests in `crates/app/tests/window_lifecycle.rs` (FR-044, SC-009):
  - Closing the window ends the app.
  - `Quit` closes the window and ends the app.
  - `ShowWindow` brings the window to the front.

### Implementation for User Story 5

- [x] T078 [US5] Implement `crates/daemon/src/reminders.rs` with `notify-rust` until T074 passes
- [x] T079 [US5] Extend `crates/daemon/src/scheduler.rs` for settings and reminder wake-ups until T075 passes; on Linux, scan for missed reminders on logind `PrepareForSleep(false)` (research R11, `dbus` approved 2026-12-01)
- [x] T080 [US5] Implement `crates/daemon/src/autostart.rs` and call it at daemon start on Linux until T076 passes
- [x] T081 [US5] Implement the sync status and Sync button in `crates/app/src/views/toolbar.rs`, the settings view in `crates/app/src/views/settings.rs`, and `SyncNow` on window open in `crates/app/src/main.rs`, until T077 passes
- [x] T104 [US5] Implement the daemon lifetime in `crates/daemon/src/lifecycle.rs`, the `ShowWindow` and `Quit` notices in `crates/core/src/ipc.rs`, and the wiring in `crates/daemon/src/main.rs`, until T101 passes
- [x] T105 [US5] Implement the tray in `crates/daemon/src/tray.rs` with the `dbus` crate (Linux target only: `org.kde.StatusNotifierItem`, `com.canonical.dbusmenu`) until T102 passes
- [x] T106 [US5] End the app when its window closes and handle `Quit` and `ShowWindow` in `crates/app/src/main.rs` and `crates/app/src/views/mod.rs` until T103 passes
- [ ] T082 [US5] Log out and back in on the reference environment. Check whether ksecretd serves `org.freedesktop.secrets` before the daemon's first sync (research R5), and record the result in `specs/001-ms-google-calendar/research.md` R5.

**Checkpoint**: US1–US5 work.

---

## Phase 8: User Story 6 - Work offline (Priority: P6)

**Goal**: Offline viewing and editing with a durable queue and user-resolved conflicts.

**Independent Test**: Go offline, edit, restart, reconnect; repeat with a conflicting Outlook edit
(quickstart.md rows 15–18).

### Tests for User Story 6 ⚠️ write first, make them fail

- [x] T083 [P] [US6] Write failing persistence tests in `crates/core/tests/offline_queue.rs`:
  - Queued PendingChange rows survive closing and reopening the database (FR-031).
  - A recurring create stores only the first occurrence, with data-model.md `Event.sync_state` = `pending` (FR-038; data-model.md PendingChange, recurring create rule).
- [x] T084 [P] [US6] Write failing conflict tests in `crates/daemon/tests/conflicts.rs` with the fake provider (FR-033):
  - The same etag means the change is sent.
  - A different etag with equal user-visible fields also means the change is sent.
  - Different fields set `PendingChange.state` = `conflict` and create a Conflict row with data-model.md `Conflict.remote_snapshot` and `Conflict.remote_etag`.
  - A remote deletion stores `Conflict.remote_snapshot` as null.
  - A 412 triggers fetch and compare.
  - `ResolveConflict { keep: mine }` re-bases `PendingChange.base_etag` and re-queues the change.
  - `keep: theirs` deletes the change and applies the remote version.
  - Nothing is overwritten before the user chooses.
- [x] T085 [P] [US6] Write failing view tests in `crates/app/tests/offline_views.rs`:
  - Events with data-model.md `Event.sync_state` = `pending` carry a "not sent" mark (FR-032).
  - The conflict dialog shows both versions and sends `ResolveConflict`.
  - Opening a period outside the window while offline shows "not available offline" after `RangeUnavailable` (FR-030).

### Implementation for User Story 6

- [x] T086 [US6] Implement the FR-038 first-occurrence rule in `crates/core/src/store/pending.rs` until T083 passes
- [x] T087 [US6] Implement conflict detection and resolution in `crates/daemon/src/conflicts.rs`, called from the push path of `crates/daemon/src/sync.rs`, plus the `ResolveConflict` command, until T084 passes
- [x] T088 [US6] Implement the pending mark, the conflict dialog in `crates/app/src/views/conflicts.rs`, and the "not available offline" state in `crates/app/src/views/mod.rs`, until T085 passes

**Checkpoint**: All user stories work.

---

## Phase 9: Polish & Cross-Cutting Concerns

- [x] T089 [P] Write `README.md` at the repository root: what the app is, supported systems, build and test commands, and a link to `specs/001-ms-google-calendar/quickstart.md` for provider registration
- [ ] T090 Measure the daemon's resident memory after the first full sync on the reference environment (research R16). Report the number to the owner, and record the agreed budget in `specs/001-ms-google-calendar/plan.md` Constraints and spec SC-006.
- [ ] T091 [P] Download the macOS and Windows CI artifacts and check that each starts, connects an account and shows its calendars (FR-035, SC-008, quickstart.md row 19). Record any gaps in `specs/001-ms-google-calendar/research.md`. Waits: the owner paused the macOS and Windows builds on 2026-12-01.
- [ ] T092 Run every scenario in `specs/001-ms-google-calendar/quickstart.md` §5 on the reference environment and fix what fails
- [ ] T093 Update `specs/001-ms-google-calendar/plan.md` and `specs/001-ms-google-calendar/research.md` with every deviation found during implementation

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: no dependencies.
- **Foundational (Phase 2)**: depends on Setup and blocks all user stories.
- **User stories (Phases 3–8)**: depend on Foundational. Run them in priority order.
- **Polish (Phase 9)**: depends on the stories in scope.

### User Story Dependencies

- **US1 (P1)**: Foundational only.
- **US2 (P2)**: reuses the US1 views (`calendars.rs`, `accounts.rs`). The Google client and
  account tests stand alone.
- **US3 (P3)**: needs a grid to open events from (US1) and at least one provider (US1 or US2).
- **US4 (P4)**: extends the US3 event dialog and push path.
- **US5 (P5)**: Foundational plus the US1 toolbar. Reminder logic stands alone.
- **US6 (P6)**: extends the US3 queue and push path.

### Within Each User Story

- Tests first, and they fail; then implementation until they pass (constitution, Principle I).
- Verification tasks against real accounts (T035, T063, T082) come before the code that depends
  on them.
- Core and store before daemon logic, and daemon logic before views.

### Parallel Opportunities

- Setup: T002–T006.
- Foundational: every test task marked [P] (T008, T010, T012, T014, T016, T018, T020, T022, T024,
  T026, T027, T029) can be written in parallel. Implementations follow their own tests.
- Within a story, all test tasks marked [P] run together; T040–T042 run together after T039.

---

## Parallel Example: User Story 1

```bash
# Write all US1 tests together (they must fail):
Task: "Graph client tests in crates/daemon/tests/msgraph.rs"
Task: "Microsoft account tests in crates/daemon/tests/accounts_msgraph.rs"
Task: "Layout tests in crates/app/tests/layout.rs"
Task: "View tests in crates/app/tests/views.rs"

# After T039, build the three views together:
Task: "Week/day grid in crates/app/src/views/time_grid.rs"
Task: "Month grid in crates/app/src/views/month.rs"
Task: "Agenda in crates/app/src/views/agenda.rs"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Phase 1: Setup.
2. Phase 2: Foundational.
3. Phase 3: US1.
4. **Stop and validate**: quickstart.md rows 1–3 on the reference environment.

### Incremental Delivery

1. Setup + Foundational gives the foundation.
2. US1 gives Microsoft read-only calendars (MVP).
3. US2 adds Google, colors and disconnect.
4. US3 adds editing; US4 adds invitations.
5. US5 adds background sync and reminders; US6 adds offline work.
6. Each story keeps the earlier ones green.

---

## Notes

- [P] tasks touch different files and have no dependencies on incomplete tasks.
- Tick a checkbox (`- [ ]` → `- [x]`) as soon as its task is verified.
- Record every deviation in plan.md or research.md when it is made.
- Commits and pushes happen only when the owner asks for them.
- No crate outside plan.md Technical Context may be added without the owner's approval
  (constitution, Principle II).
