# Implementation Plan: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Branch**: `001-ms-google-calendar` (not created yet) | **Date**: 2026-11-30 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/001-ms-google-calendar/spec.md`

## Summary

A desktop calendar for Linux (primary), with builds for macOS and Windows. It shows and edits the
events of several Microsoft (work and personal) and Google accounts in day, week, month and
agenda views. A separate, light background daemon starts at login with a tray icon (Linux) and
runs exactly as long as that icon; the window process ends when its window closes. It syncs by
polling every 15
minutes by default, sends queued changes, resolves conflicts through the user, and shows reminder
notifications. A local SQLite copy covers today ± 3 months for offline use.

The approach is a Rust workspace with three crates: a shared core, a blocking daemon without an
async runtime, and a GPUI app (`gpui-kit`). Only the daemon talks to the network. Details are in
[research.md](research.md).

## Technical Context

**Language/Version**: Rust stable, minimum 1.92 (gpui-kit), edition 2024

**Primary Dependencies** (all approved by the owner on 2026-11-30):

| Crate | Used in | Purpose |
|-------|---------|---------|
| `gpui-kit` 0.11 (pins `gpui-pre` =0.3.14) | app | UI toolkit (owner's choice) |
| `rusqlite` (bundled) | core | local store |
| `jiff` | core, daemon, app | dates and IANA time zones |
| `serde`, `serde_json` | core, daemon | JSON for APIs and IPC |
| `interprocess` | core | app ↔ daemon local socket |
| `ureq` 3 (rustls + ring) | daemon | HTTPS |
| `ring` (already in the tree via ureq) | daemon | SHA-256 and randomness for own OAuth code |
| `keyring-core` + `dbus-secret-service-keyring-store` (feature `crypto-rust`, required; avoids system OpenSSL) / `apple-native-keyring-store` / `windows-native-keyring-store` | daemon | refresh tokens in the OS secret store |
| `notify-rust` (Linux: libdbus feature `d`) | daemon | desktop notifications |
| `open` | daemon | opens the browser for sign-in |
| `mockito` (dev only) | daemon | fake HTTP servers in tests |
| `rust-i18n` 4 (already in the tree via gpui-component; approved 2026-11-30) | app | English and Ukrainian UI texts, Ukrainian texts for gpui-component (`extend!`) |
| `sys-locale` 0.3 (already in the tree via GPUI; approved 2026-11-30) | app | system language on Linux, macOS and Windows |
| `dbus` (already in the tree via notify-rust; Linux only; approved 2026-12-01) | daemon | own tray code (StatusNotifierItem + DBusMenu, research R17) and logind `PrepareForSleep` (research R11) |

Own code instead of crates: OAuth (PKCE, loopback), base64url and percent-encoding, migrations,
autostart file, data paths, error types, logging to stderr.

**Storage**: SQLite file per user (WAL) in the user data directory; refresh tokens in KWallet
(Secret Service), Keychain or Credential Manager. See [data-model.md](data-model.md).

**Testing**: `cargo test --workspace`, test-first. `mockito` for provider clients, an in-process
fake provider for the sync engine, and gpui-kit `test-support` for views. Manual end-to-end
checks are in [quickstart.md](quickstart.md).

**Target Platform**: Linux (primary): Arch Linux + KDE Plasma 6, Wayland or X11, Vulkan 1.3. Builds
for macOS 12+ and Windows 10 1903+ (DirectX 11) from GitHub Actions; paused by the owner on
2026-12-01 (Deviations).

**Project Type**: desktop application (GUI process + background daemon)

**Performance Goals**:
- A change made in Outlook or Google appears within the sync interval, 15 minutes by default
  (SC-003).
- Sync on window open and on the Sync button runs at once (SC-004).
- Each sync downloads only changes, apart from one window re-initialisation per day.

**Constraints**:
- Between syncs the daemon sleeps and wakes only for syncs and reminders (FR-028).
- The daemon links no GPUI.
- The daemon memory budget is set with the owner after the first measurement (research R16).
- The app works offline for today ± 3 months.
- Graph allows 4 concurrent requests per mailbox; Google allows 600 requests per minute per
  user.

**Scale/Scope**: one user per installation, several accounts per provider, ± 3 months of events
per calendar.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate | Pre-research | Post-design |
|------|--------------|-------------|
| **I. Test-First**: the plan states how each user story is tested, and the task order puts tests first | PASS: test strategy defined per crate (research R14) | PASS: each user story maps to automated tests (below) and manual checks in quickstart.md; `/speckit-tasks` must order tests before implementation |
| **II. Simplicity**: every dependency, tool and service is listed with the owner's approval; every component traces to a requirement | PASS: all crates approved on 2026-11-30; GitHub Actions approved | PASS: no crate beyond the approved list; each crate traces to a requirement (below); no hosted service |

**Test coverage per user story** (Principle I):

| Story | Automated tests |
|-------|-----------------|
| US1 Microsoft | Graph client against `mockito` (calendars, delta pages, `@removed`, re-init, consent error); store round-trip; grid layout functions |
| US2 Google | Google client against `mockito` (calendarList, syncToken, 410, instances); color selection; disconnect cascade |
| US3 Edit | pending-change queue; per-scope request mapping ([contracts/providers.md](contracts/providers.md)); FR-037 detection of later exceptions |
| US4 Invitations | RSVP and attendee request bodies for both providers |
| US5 Sync + reminders | scheduler timeouts; reminder computation; hidden-calendar filter; missed-reminder scan; IPC round-trip |
| US6 Offline | queue survives reopen of the database; conflict detection and both resolutions; first-occurrence-only create |

**Traceability** (Principle II):

| Component | Requirement |
|-----------|-------------|
| daemon process and crate | FR-022, FR-028 |
| `interprocess` | FR-025, FR-026, FR-027 |
| `rusqlite` | FR-030, FR-031 |
| `keyring-core` and stores | FR-004, FR-005, FR-007 |
| `notify-rust` | FR-029, FR-036 |
| `ureq`, `ring`, `open` | FR-001, FR-002, FR-004 |
| `jiff` | event times, time zones |
| `mockito` | Principle I |
| GitHub Actions | FR-035 |

## Project Structure

### Documentation (this feature)

```text
specs/001-ms-google-calendar/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0
├── data-model.md        # Phase 1
├── quickstart.md        # Phase 1
├── contracts/
│   ├── ipc.md           # app ↔ daemon protocol
│   └── providers.md     # Microsoft Graph / Google Calendar operations
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks, not created here)
```

### Source Code (repository root)

```text
Cargo.toml                    # workspace
justfile                      # build, test, check, run (owner request)
.env.example                  # OAuth client ID names for .env
crates/
├── core/                     # astro-core (library; no network, no GPUI)
│   ├── src/
│   │   ├── lib.rs
│   │   ├── model.rs          # Account, Calendar, Event, Attendee, PendingChange, Conflict
│   │   ├── series.rs         # later-exception detection (FR-037)
│   │   ├── store/
│   │   │   ├── mod.rs        # open, WAL, busy_timeout
│   │   │   ├── schema.rs     # migrations on user_version
│   │   │   ├── queries.rs    # reads, settings, colors, sync state
│   │   │   ├── remote.rs     # provider data into the store, never over local changes
│   │   │   ├── reminders.rs  # reminder candidates, delivered reminders, last scan time
│   │   │   └── pending.rs    # enqueue API for the app, conflicts
│   │   ├── ipc.rs            # message types + local-socket client/server helpers
│   │   └── paths.rs          # per-OS data directory
│   └── tests/
├── daemon/                   # astro-daemon (binary; no GPUI)
│   ├── build.rs              # OAuth client IDs from the environment or .env
│   ├── build_env.rs          # minimal .env reader, shared with its test
│   ├── src/
│   │   ├── main.rs           # single instance, IPC thread, start-up
│   │   ├── scheduler.rs      # wait/wake logic, sync gate, instance lock
│   │   ├── server.rs         # IPC server, broadcast to connected apps
│   │   ├── config.rs         # compiled-in OAuth client configuration
│   │   ├── http.rs           # ureq agent, error mapping
│   │   ├── oauth.rs          # PKCE + loopback + token refresh
│   │   ├── tokens.rs         # access tokens from stored refresh tokens
│   │   ├── accounts.rs       # connect, reconnect, disconnect
│   │   ├── secrets.rs        # SecretStore trait + keyring-core
│   │   ├── provider/
│   │   │   ├── mod.rs        # Provider trait, error mapping
│   │   │   ├── msgraph.rs
│   │   │   └── google.rs
│   │   ├── sync.rs           # window, cursors, pull and push
│   │   ├── conflicts.rs      # detection and resolution (FR-033)
│   │   ├── reminders.rs      # computation, delivery, missed scan
│   │   ├── lifecycle.rs      # when the daemon stops; opening the window (FR-022, FR-044)
│   │   ├── tray.rs           # tray icon and menu over D-Bus (Linux, research R17)
│   │   └── autostart.rs      # XDG autostart file (Linux)
│   └── tests/
└── app/                      # astro-calendar (library + binary; GPUI)
    ├── build.rs              # rebuild when locales/ changes
    ├── locales/app.yml       # en + uk texts, uk texts for gpui-component
    ├── src/
    │   ├── lib.rs            # modules, rust-i18n setup
    │   ├── main.rs           # window (the app ends with it), SyncNow on open
    │   ├── daemon_link.rs    # connect / start the daemon, receive events
    │   ├── i18n.rs           # language choice (setting or system), 12/24-hour time
    │   ├── layout.rs         # pure grid layout (overlaps, all-day, multi-day, agenda days)
    │   └── views/            # mod, toolbar, time_grid, month, agenda, calendars, accounts,
    │                         # event_dialog, event_details, prompts, settings, conflicts
    └── tests/
.github/workflows/ci.yml      # Linux: fmt, clippy, tests on every PR and push to main; release by hand
```

**Structure Decision**: a Cargo workspace with three crates (owner's choice, research R2). The
`core` crate holds everything both processes share and has no network or UI code. The `daemon`
crate holds all network, OAuth, secrets and notification code. The `app` crate holds GPUI only.

## Complexity Tracking

No Constitution Check violations. Nothing to justify.

## Deviations

Changes made during implementation, recorded when they were made.

- **2026-11-30, `dbus-secret-service-keyring-store`**: needs one crypto backend feature; `crypto-rust`
  is enabled so that no system OpenSSL is required.
- **2026-11-30, jiff `serde` feature**: enabled so IPC messages carry civil dates.
- **2026-11-30, `AccountErrorReason::NotConfigured`**: added to the IPC contract for builds without a
  client ID.
- **2026-11-30, Event.start/end**: timed events allow `end == start`. Outlook and Google contain
  zero-length events, and rejecting them would fail the whole sync. data-model.md is updated.
- **2026-11-30, removed calendars with unsent changes**: the calendar is kept and its changes are
  marked `failed`, so nothing is dropped silently (spec edge case).
- **2026-11-30, app crate has a library target**: `crates/app/src/lib.rs` holds the modules so
  that the tests in `crates/app/tests/` can use them; `main.rs` only starts the app.
- **2026-11-30, daemon link retries without end**: contracts/ipc.md says the app "retries for a
  few seconds". The link retries every second for as long as the app runs, so it also reconnects
  after a daemon restart (T029). It starts the daemon again only after the previous start has
  exited.
- **2026-11-30, owner decisions on the UI** (spec FR-039 … FR-042): English and Ukrainian with
  `rust-i18n`, system language through `sys-locale`, 12/24-hour time, first day of the week and
  the last view as settings, and an endless agenda list. New tasks T094 … T098. Later the same
  day: the light or dark theme follows the system (FR-043, tasks T099 … T100).
- **2026-11-30, `.env` for the client IDs** (owner request): `crates/daemon/build.rs` reads
  `ASTRO_MS_CLIENT_ID`, `ASTRO_GOOGLE_CLIENT_ID` and `ASTRO_GOOGLE_CLIENT_SECRET` from `.env` in
  the workspace root when the environment does not set them. Own reader, no dependency; `.env` is
  git-ignored.
- **2026-11-30, Google sync details (US2)**: the calendar list is read in full on every sync
  instead of with its own syncToken; `SyncBatch` gains `series_refreshed` so that occurrences a
  series no longer has are deleted; changed occurrences from `instances` are recognised by
  comparing them with the master; the daily instance refresh reuses the daily window
  re-initialisation (research R8). Disconnect deletes the refresh token first, so a failing
  secret store keeps the account for a retry (FR-007).
- **2026-12-01, tray and daemon lifetime** (owner decision, spec FR-022, FR-044, SC-009): the
  daemon owns a tray icon (Linux, own code on `dbus`) and runs exactly as long as it. "Open
  calendar" starts the app, or asks a running one to come to the front; "Quit" tells every app to
  close, then the daemon exits. The app process ends when its window closes. On macOS and
  Windows the daemon exits when the last app disconnects. New IPC notices `ShowWindow` and
  `Quit` (contracts/ipc.md). New tasks T101 … T106.
- **2026-12-01, tray details chosen during T104 … T106** (for the owner to confirm):
  - The icon is the theme icon `x-office-calendar` (freedesktop icon naming).
  - Owner correction the same day: a left click on the icon opens the calendar like "Open
    calendar" (`Activate`, `ItemIsMenu` false); the right button opens the menu. The tooltip says
    "Astro Calendar".
  - The menu texts follow the language setting, else the system language, and change on
    `SettingsChanged`. `Language::from_locale` moved to `astro-core`; the daemon uses the
    approved `sys-locale` for the system language.
  - A second "Open calendar" while the started app has not connected yet starts nothing.
  - The tray registers again when a watcher appears (a tray that starts after the daemon, a
    Plasma restart). If no watcher is present at the moment the last app disconnects, the
    daemon stops (FR-044).
  - After `Quit`, the app's daemon link neither reconnects nor starts the daemon again.
  - The app ends through `quit_with_last_window` (`QuitMode::Explicit` plus a window-closed
    hook) on every system, because GPUI keeps a windowless app alive on macOS.
  - The window tests call `allow_parking`, because the link thread wakes the UI task through a
    real socket.
- **2026-12-01, the app's name** (owner correction): users see "Astro Calendar" (the name in the
  constitution) in the window title, the tray tooltip, the sign-in pages and messages; it is
  `astro_core::APP_NAME`. `astro-calendar` stays only as an identifier: crate and binary names,
  the Wayland app id, the tray item id, the data directory, the secret store service and the
  HTTP user agent.
- **2026-12-01, macOS and Windows builds paused** (owner decision): CI builds and tests Linux
  only. FR-035, SC-008 and task T091 wait until the owner resumes these builds.
- **2026-12-01, no GitHub builds before a release** (owner decision, later the same day): the
  workflow no longer runs on push or pull request, only when started by hand
  (`workflow_dispatch`). Automatic builds return when the owner approves a stable version for
  release. Until then `just check` on the reference environment is the gate.
- **2026-12-01, checks always run** (owner decision, replaces the release-build part above only
  for checks): fmt, clippy and tests run on every pull request and push to main inside the prebuilt
  GHCR image (`.github/ci/Dockerfile`); the release build and its artifacts still run only by
  hand (`workflow_dispatch`).
- **2026-12-01, editing details chosen during T055 … T067** (US3, for the owner to confirm):
  - Google updates and the cancelling of one occurrence use `PATCH` with `If-Match`, not `PUT`:
    a `PUT` replaces the whole event and would clear fields the app does not store (reminder
    overrides, conference data, colors). contracts/providers.md is updated.
  - The event form and the event details open in place of the calendar body, like the
    settings, rather than in a modal `Dialog`. Start and end use the `DatePicker` with its time
    field (no separate `TimeField`); an all-day event shows its last day, stored as the
    exclusive end. Recurrence is chosen with five buttons instead of a `Select`: none, every
    day, week, month or year, from the first day on, without an end. Guests are email addresses
    separated by commas.
  - "Entire series" from one occurrence moves the master by as much as the occurrence moved
    and gives it the new length. "This and following" ends the old series the day before
    (Graph `endDate`) or one second before (Google `UNTIL`); the new series keeps an end date
    but not a count, and a split at the first occurrence changes the whole series.
  - Until the provider accepts a change, only the edited row shows the new values; the other
    occurrences change at the next sync. A queued delete of a series, or of this and the
    following occurrences, hides them at once.
  - A permanent error (read-only calendar, calendar gone) marks the change `failed` and gives
    the event back its `synced` state, so the next sync shows the provider's version; the
    failed row stays for the user to see.
  - Each sync pulls, then sends the queued changes. `ChangesQueued` sends at once; when it
    accepted anything, that account is pulled again, so a new series shows all occurrences.
    Syncs and sends run on one background worker (`scheduler::Jobs`), so no change goes out
    twice at the same time. Changes of an event with a conflict wait for the user.
- **2026-12-01, invitation details chosen during T068 … T073** (US4, for the owner to confirm):
  - Accept and Decline appear when the event carries an answer of the user's own (no answer
    yet, accepted, declined, maybe). An event the user organises, or a Google event without
    guests (no answer at all), has neither. The answer shows at once and is sent like every
    change.
  - Graph does not flag the user's own attendee entry; the daemon marks the entry with the
    account's address. The Google answer is sent without `If-Match`, so it never conflicts.
  - The details list the organiser, then every guest with their answer. The form edits guests
    as one field of addresses; the attendee list goes to the provider only when it changed.
- **2026-12-01, sync and reminder details chosen during T074 … T081** (US5, for the owner to
  confirm):
  - A reminder is due when its time came since the daemon last looked, however long ago that
    was (FR-036), or when its event has not started yet (an event synced after its reminder
    time). The very first scan shows nothing older, so a new account does not flood the
    desktop with past reminders. A notification that fails is tried again at the next wake
    while its event is still ahead. All-day reminders count from local midnight.
  - The notification shows the title, the start time in the time format setting, and the
    place.
  - After a resume (logind `PrepareForSleep(false)`) the daemon shows missed reminders and
    also syncs. After every background sync or send it looks for reminders again, so a new
    event's reminder is not late.
  - The settings offer 5, 15, 30 and 60 minutes. The toolbar shows "Syncing…" or the time of
    the last successful sync; an account's last sync error shows under it in the accounts
    panel. The daemon clears a stale "syncing" mark at start.
  - The autostart file is written once and never changed afterwards, so the user can turn
    autostart off with `Hidden=true` in it.
- **2026-12-01, offline and conflict details chosen during T083 … T088** (US6, for the owner
  to confirm):
  - T086 needed no new code: `queue_create` (T061) already stores a recurring event as its
    first occurrence, marked as not sent.
  - Before an update or a delete is sent, the daemon fetches the event (one extra request per
    change). After a 412 it compares the fields even when the etag looks unchanged, and sends a
    change at most twice. Deleting an event the provider deleted too is no conflict. Answers to
    invitations are not compared.
  - Unsent events carry "↑" before their title, events in conflict "!". Each conflict and each
    failed change gets a line above the calendar: "Choose a version" opens both versions side
    by side in place of the calendar body ("Keep mine", "Keep theirs", "Later"); a failed
    change can be dismissed, which removes an event that never reached the provider.
  - The app sends `ResolveConflict`; when the daemon is not running, it applies the choice to
    the store itself, and the daemon sends a kept change when it starts.
- **2026-11-30, UI details chosen during T040 … T045** (for the owner to confirm): the time grid
  opens scrolled to one hour before the current time; the agenda first loads one month before
  and two months after the selected month and loads another month when scrolled within 300 px
  of an end; settings open in place of the calendar body; a date or "+N more" in the month
  grid opens that day.
- **2026-11-30, `crates/app/build.rs`**: one `cargo:rerun-if-changed=locales` line.
  `rust_i18n::i18n!` reads the translation files at compile time, but Cargo does not see them, so
  a change to `app.yml` alone would not rebuild the app.

## Open Items (outside this plan's gates)

- **Daemon memory budget**: measure after the first working sync, then the owner decides
  (research R16).
- **Immediate reminders after resume**: resolved 2026-12-01. The owner approved `dbus` as a
  direct dependency (with the tray); the daemon subscribes to logind `PrepareForSleep` (research
  R11, task T079).
- **Login on a Linux desktop without a tray** (with T080): the autostarted daemon then has no
  tray icon and no window, but no app has disconnected yet, so it keeps running until the first
  window closes. The owner decides whether it must exit at once (FR-044).
- **Code signing** for macOS and Windows: decided before the first release.
- **Unconfirmed provider facts** get early verification tasks: the Graph per-calendar delta path
  (R7), Google `UNTIL` split behaviour (R10), and the ksecretd start order at login (R5).
