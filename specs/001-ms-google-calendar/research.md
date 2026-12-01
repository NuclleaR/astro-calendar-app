# Research: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Date**: 2026-11-30 | **Plan**: [plan.md](plan.md) | **Spec**: [spec.md](spec.md)

Facts were checked against official sources on 2026-11-30. Every dependency below was approved by
the owner on 2026-11-30 (constitution, Principle II). "Unconfirmed" marks a fact the official
documentation does not state; such items get an early verification task.

## R1. UI toolkit

- **Decision**: Rust with `gpui-kit` 0.11 from crates.io (the renamed gpui-component project). It
  pins `gpui-pre` `=0.3.14`, a weekly crates.io snapshot of Zed's GPUI. The app depends on
  `gpui-kit` only and never on a separate GPUI version.
- **Rationale**: The owner chose GPUI + gpui-component. The official `gpui` crate on crates.io
  is stale (0.2.2, 2025-10-22); the GPUI Kit docs recommend `gpui-kit` alone. It provides
  DatePicker, TimeField, VirtualList, Select, Input, Dialog, Notification, ColorPicker, Switch,
  Sidebar, Tabs and Settings. Calendar and TimeField use `jiff`, which matches R9.
- **Gap**: there is no day/week time grid and the Calendar has no event markers. The app builds
  its own week/day grid and month grid. Aviary (Apache-2.0, GPUI Kit, has a week grid) is the
  reference: https://github.com/Catvert/aviary.
- **Platform facts**: Linux renders through wgpu/Vulkan (Vulkan 1.3 driver, xdg-desktop-portal),
  Wayland and X11. macOS uses Metal (runs on 12+, building needs Xcode Command Line Tools).
  Windows uses Direct3D 11 (Windows 10 1903+, building needs MSVC Build Tools, Windows SDK,
  CMake). Cross-compiling is impractical; native CI runners are the norm. Minimum Rust: 1.92.
- **Alternatives**: `gpui-component` + `gpui-pre` pinned by hand (same code, manual version
  matching); git dependency on Zed (manual compatibility with gpui-component).

## R2. Process architecture

- **Decision**: Cargo workspace with three crates:
  - `astro-core` (library): domain model, SQLite store, IPC protocol, data paths;
  - `astro-daemon` (binary): providers, OAuth, sync, reminders, notifications, autostart;
  - `astro-calendar` (binary): the GPUI app.

  Only the daemon talks to the network. The app reads the store, writes pending changes, and
  sends commands to the daemon over IPC. If the daemon is not running, the app starts it.
- **Rationale**: FR-022 and FR-028 need a light daemon. A separate crate guarantees that the
  daemon never links GPUI or the UI stack. One network owner means one OAuth, retry and
  conflict path.
- **Alternatives**: one crate with two binaries and a GPUI feature flag (weaker guarantee);
  network code in both processes (duplicated logic).

## R3. HTTP and concurrency

- **Decision**: blocking `ureq` 3 (rustls with ring, webpki roots), no async runtime in the
  daemon. The daemon has one scheduler loop that waits on `mpsc::Receiver::recv_timeout` until
  the next sync or reminder, one IPC accept thread, and one worker thread per account during a
  sync. Inside an account, requests run one after another, which keeps Graph's limit of 4
  concurrent requests per mailbox.
- **Rationale**: few dependencies, no tokio/hyper/aws-lc build, and the daemon sleeps between
  syncs. The load is a few accounts every 15 minutes.
- **Alternatives**: tokio + reqwest (easier fan-out and cancellation, but tokio, hyper and
  aws-lc-rs with a cmake build; GPUI does not use tokio).

## R4. Local storage

- **Decision**: `rusqlite` with the `bundled` feature. One database file per user in the data
  directory (R15), WAL mode, `busy_timeout` in both processes. Migrations are hand-rolled with
  `PRAGMA user_version`. The daemon sends a `DataChanged` IPC event after each write
  transaction. The app also checks `PRAGMA data_version` when it gains focus.
- **Rationale**: one SQLite version on all three systems; WAL lets the app read while the
  daemon writes. Both processes may write (the app writes pending changes and settings), and
  `busy_timeout` serialises the writers.
- **Alternatives**: `sqlx` (async, macros, runtime); `rusqlite_migration` (about 20 lines of own
  code do the same).

## R5. Secret storage

- **Decision**: `keyring-core` 1.x with one store per system:
  - Linux: `dbus-secret-service-keyring-store` (libdbus, blocking). On Plasma 6, ksecretd
    serves `org.freedesktop.secrets`.
  - macOS: `apple-native-keyring-store` (Keychain).
  - Windows: `windows-native-keyring-store` (Credential Manager).

  The store holds one refresh token per account. Access tokens stay in memory only.
- **Rationale**: one synchronous API on all systems. The libdbus store avoids a second D-Bus
  stack, because `notify-rust` also uses libdbus (R11).
- **Risk**: KWallet ships no D-Bus activation file for `org.freedesktop.secrets`. If ksecretd
  has not started yet at login, the daemon marks secret access as failed and retries at the
  next sync. (Unconfirmed: the start order on Arch.) The keyring API was split into several
  crates in 2026; the risk is accepted.
- **Alternatives**: `oo7` and `secret-service` (Linux only, async); the zbus store (pins zbus 5
  next to zbus 6 from other crates).

## R6. OAuth

- **Decision**: own code for the authorization code flow with PKCE (S256), without client
  secret for Microsoft and with the non-secret desktop client secret for Google. SHA-256 and
  random bytes come from `ring`, which `ureq`/rustls already brings in. The flow:
  1. The daemon creates the verifier, challenge and `state`.
  2. It listens on `127.0.0.1:0` with std `TcpListener`.
  3. It opens the browser with `open`.
  4. It accepts one redirect, checks `state`, and answers with a static HTML page.
  5. It exchanges the code and stores the refresh token.

  Base64url and percent-encoding are about 30 lines of own code.
- **Microsoft**:
  - Authority `/common`; scopes `openid profile offline_access User.Read Calendars.ReadWrite`.
  - Redirect URI `http://127.0.0.1`, added through the app manifest (any port matches).
  - Refresh tokens last 90 days and rotate on every use, so the daemon stores the new one each
    time. `invalid_grant` means "sign in again" (FR-006).
- **Google**:
  - Desktop app client, loopback `http://127.0.0.1:<port>`.
  - Scopes `openid email https://www.googleapis.com/auth/calendar.calendarlist.readonly
    https://www.googleapis.com/auth/calendar.events`. All scopes are requested at once,
    because installed apps get no incremental authorization.
  - The app reads the granted `scope` and reports missing ones.
  - There is a limit of 100 refresh tokens per account per client; the oldest token dies
    silently.
- **Client IDs**: compile-time environment variables (`ASTRO_MS_CLIENT_ID`,
  `ASTRO_GOOGLE_CLIENT_ID`, `ASTRO_GOOGLE_CLIENT_SECRET`) read with `option_env!`. In CI they
  are repository secrets. A build without an ID disables that provider and says so. Nothing
  secret-looking is committed.
- **Rationale**: two POST requests and one URL; the `oauth2` crate would need a ureq 3 adapter
  and brings `chrono`, `rand` 0.8 and `thiserror` 1. Cryptography is not hand-written.
- **Alternatives**: `oauth2` 5.0; own code with `sha2` + `getrandom`; device code flow (many
  tenants block it).

## R7. Microsoft Graph sync

- **Decision**: For each calendar, use `GET /me/calendars/{id}/calendarView/delta` with
  `startDateTime` = today − 3 months and `endDateTime` = today + 3 months.
  - Follow `@odata.nextLink` until `@odata.deltaLink`, then store the delta link.
  - The window is fixed inside the token. The daemon re-initialises the delta on the first
    sync of a new local day.
  - `@removed` items are deleted locally. Items outside the window are ignored.
  - `syncStateNotFound` or 410 starts a full re-initialisation of that calendar.
  - Calendars come from `GET /me/calendars` on every sync.
- **Details**:
  - Delta returns single events, occurrences and exceptions, but no series master. The store
    keeps `seriesMasterId`, and the master is fetched only for series edits.
  - Times are read in UTC (no `Prefer: outlook.timezone`); `originalStartTimeZone` is kept.
  - Writes send the IANA zone name. If Graph rejects it, the daemon checks
    `/me/outlook/supportedTimeZones(TimeZoneStandard='Iana')`. A CLDR Windows-zone table is
    added only if tests show it is needed.
  - 429 is handled with `Retry-After`, otherwise exponential backoff. The limit is 10,000
    requests per 10 minutes per app per mailbox.
  - Calendar color: `hexColor` when set, otherwise a fixed table that maps the `color` enum to
    hex.
- **Risk (unconfirmed)**: the v1.0 reference documents delta only for the default calendar;
  the per-calendar path is documented on beta. The first provider task verifies the path. The
  fallback is a full `calendarView` fetch of the window on every sync.
- **Alternatives**: `/me/events/delta` (beta only, returns id/type/start/end only).

## R8. Google Calendar sync

- **Decision**:
  - Calendars come from `calendarList.list`, in full on every sync (2026-11-30: no syncToken;
    the engine removes calendars that are no longer listed, and the list is one small request).
  - Events, per calendar: `events.list` with `singleEvents=false` and `showDeleted=true`.
    The initial request sets `timeMin` = today − 3 months. Every later request sends only
    `syncToken` (+ `pageToken`). `nextSyncToken` is stored from the last page.
  - For each recurring master in a result, `events.instances` with `timeMin`/`timeMax` = the
    window materialises the occurrences.
  - On the first sync of a new local day, the instances of all recurring masters are
    refreshed for the new window. This happens through the engine's daily re-initialisation:
    a new window drops the syncToken, so the full listing returns every master again.
  - After each `instances` call, stored occurrences of that series that are no longer listed
    are deleted (`SyncBatch.series_refreshed`). A cancelled event without `recurringEventId`
    may be a master, so its occurrences are deleted with it.
  - `instances` does not mark changed occurrences. An instance counts as an exception when its
    start differs from `originalStartTime`, or its length, title, location or description
    differ from the master's (needed for FR-037).
  - `status=cancelled` deletes the event or hides that occurrence.
  - 410 Gone wipes the calendar and runs a full sync.
- **Rationale**: `syncToken` cannot be combined with `timeMin`/`timeMax`. `singleEvents=true`
  without `timeMax` would expand open-ended series (unconfirmed how far), so masters +
  instances keep expansion on the server without local RRULE code.
- **Details**:
  - Quota: 600 requests per minute per user. 403/429 `rateLimitExceeded` or
    `userRateLimitExceeded`, and 500, use truncated exponential backoff.
  - Colors come from calendarList `backgroundColor`/`foregroundColor`.
- **Alternatives**: windowed `events.list` without syncToken on every sync (simple, but
  downloads everything every 15 minutes).

## R9. Time and time zones

- **Decision**: `jiff` 1.x. The system zone comes from `jiff` (TZ, `/etc/localtime`, Windows
  API mapped to IANA). Timed events are stored as UTC instants plus their IANA zone. All-day
  events are stored as civil dates with an exclusive end.
- **Rationale**: one crate with a bundled tzdb on all systems; gpui-kit uses it too.
- **Alternatives**: `chrono` + `chrono-tz` + `iana-time-zone` (three crates).

## R10. Recurring events, invitations and conflicts

- **Edit scopes**:

  | Scope | Microsoft Graph | Google Calendar |
  |-------|-----------------|-----------------|
  | This occurrence | PATCH / DELETE the occurrence id | update the instance; cancel = `status: cancelled` |
  | Entire series | PATCH / DELETE the series master | update / delete the master |
  | This and following | PATCH master `recurrence.range.endDate`, then POST a new series | set `UNTIL` on the master RRULE, then insert a new series |

  Neither provider supports "this and following" natively (unconfirmed for Google; Graph
  confirmed only in Q&A). The split drops individual changes on later occurrences. The app
  detects later exceptions locally and warns first (FR-037). A recurring event created
  offline shows its first occurrence only (FR-038), so no `rrule` crate is needed.
- **RSVP**:
  - Microsoft: `POST /me/events/{id}/accept|decline` with `sendResponse: true`.
  - Google: `events.patch` with `attendeesOmitted: true` and only the user's own attendee
    entry (`self: true`) carrying the new `responseStatus`, plus `sendUpdates=all`.
  - Adding attendees: send the full attendee list; Google uses `sendUpdates=all`.
- **Conflicts (FR-033)**: Each pending change stores a base snapshot of the event and its
  etag. Before sending, the daemon fetches the current event:
  - Same etag: send. Google gets `If-Match` (412 on mismatch).
  - Different etag: compare the user-visible fields with the base snapshot. Equal fields mean
    no conflict; this covers Graph's spurious etag changes. Different fields mean a
    `Conflict`.
  - Graph `If-Match` is not documented (a Q&A test shows a 412), so a 412 from either provider
    triggers the same fetch-and-compare.
  - On resolution, "keep mine" re-bases the change on the current etag and sends it; "keep
    theirs" drops it.

## R11. Reminders and notifications

- **Decision**: The daemon computes reminder times from the store:
  - Microsoft: `isReminderOn` + `reminderMinutesBeforeStart`.
  - Google: popup overrides, or the calendar's `defaultReminders` when `useDefault`.

  Hidden calendars are skipped (FR-029). A `delivered_reminders` table makes each reminder fire
  once. The scheduler's timeout is the earlier of the next sync and the next reminder. On every
  wake and at start, the daemon shows all undelivered reminders whose time has passed, with no
  cut-off (FR-036). Notifications use `notify-rust`; on Linux the libdbus backend
  (`default-features = false`, feature `d`).
- **Resume**: `recv_timeout` uses a monotonic clock that stops during suspend. On Linux the
  daemon subscribes to the logind `PrepareForSleep(false)` signal through the `dbus` crate
  (approved 2026-12-01 together with the tray, R17) and scans for missed reminders right at
  resume. Elsewhere missed reminders appear at the next scheduled wake, at most one sync
  interval late; they are still shown, as FR-036 requires.
- **macOS/Windows**: notifications are not required in V1 (FR-035). macOS needs the daemon
  inside an `.app` bundle for the modern notification API; Windows needs an AppUserModelID.
  Both are later work.

## R12. IPC and single instance

- **Decision**: `interprocess` local sockets: a Unix socket on Linux/macOS and a named pipe on
  Windows. The name is per user. The protocol is newline-delimited JSON
  ([contracts/ipc.md](contracts/ipc.md)). A single daemon instance is enforced with std
  `File::try_lock` on a lock file in the data directory.
- **Alternatives**: zbus/D-Bus (Linux only); std TCP on 127.0.0.1 with a token.

## R13. Autostart

- **Decision**: On Linux the daemon writes `~/.config/autostart/astro-daemon.desktop` on first
  start if it is missing. Plasma 6 starts it as a systemd unit; the daemon does not fork. On
  macOS and Windows the app starts the daemon when it opens, and the daemon stops when the last
  app disconnects (FR-044); login autostart there comes later. No crate is needed.
- **Alternatives**: `auto-launch` (covers all three systems; its dependencies were not checked).

## R14. Testing

- **Decision**: Test-first per the constitution.
  - `astro-core`: unit tests with a temporary SQLite file.
  - `astro-daemon`: provider clients against `mockito` servers. The sync engine and conflict
    logic run against an in-process fake provider behind a `Provider` trait. OAuth runs
    against `mockito` plus a real loopback listener.
  - `astro-calendar`: event layout for the grids as pure functions with unit tests; views
    through gpui-kit's `test-support` feature (`#[gpui::test]`, `TestAppContext`).
  - Live provider checks are manual ([quickstart.md](quickstart.md)).
- **CI**: GitHub Actions in `github.com/NuclleaR/astro-calendar-app`.
  - Ubuntu runs the full test suite (with `mesa-vulkan-drivers` for rendering tests).
  - macOS and Windows build all crates and run the `astro-core` and `astro-daemon` tests.
    Paused by the owner on 2026-12-01; the workflow has the Linux job only.
  - Since 2026-12-01 the workflow runs only when started by hand, until the owner approves a
    stable version for release.
  - Each run uploads build artifacts. Code signing is decided before the first release.

## R15. Data locations

- **Decision**: std environment variables only:
  - Linux: `$XDG_DATA_HOME` or `~/.local/share/astro-calendar`.
  - macOS: `~/Library/Application Support/astro-calendar`.
  - Windows: `%APPDATA%\astro-calendar`.

  Logs go to stderr; on Linux the journal captures them.

## R16. Daemon memory budget

- **Decision**: deferred by the owner. After the first working sync, the daemon's resident
  memory is measured on the reference environment, and the owner sets the budget then.

## R17. Tray icon and daemon lifetime (added 2026-12-01)

- **Decision** (owner): the daemon owns the tray icon and runs exactly as long as it (FR-022,
  FR-044). The window process ends when its window closes, so it frees its memory (measured on
  the reference environment, debug builds: daemon about 12 MB, open window about 277 MB).
  - Linux: own code on the `dbus` crate (already in the tree through notify-rust's libdbus
    backend). The daemon exports `org.kde.StatusNotifierItem` and `com.canonical.dbusmenu`
    on the session bus and registers with `org.kde.StatusNotifierWatcher`, which Plasma
    provides. The menu has "Open calendar" and "Quit"; it opens with the right mouse button, and
    a left click on the icon (`Activate`) does what "Open calendar" does. If no watcher is present (a desktop
    without a tray), the daemon behaves as on macOS and Windows: it stops when the last app
    disconnects, so it never runs without a visible tray icon or window.
  - "Open calendar": if an app is connected, the daemon sends it `ShowWindow`; otherwise it
    starts the app binary that sits next to its own executable.
  - "Quit": the daemon sends `Quit` to every app, then exits.
  - macOS and Windows (V1): no tray. The daemon exits when the last app disconnects.
- **Alternatives**: `ksni` (Linux SNI crate, more dependencies); `tray-icon` (all three systems,
  but GTK3 and libappindicator on Linux and a GUI event loop in the daemon); keeping the window
  process alive in the tray (about 270 MB more while hidden).

## Provider setup facts (for the owner)

- **Microsoft**: a personal account alone cannot register apps any more. A free Azure account
  (phone + card, about a $1 temporary hold) gives an Entra tenant. The registration supports
  "any Entra ID tenant + personal Microsoft accounts" as a public client. Default tenant
  policy blocks user consent for `Calendars.*`, so a work account likely needs admin consent.
  Personal accounts are not affected. The consent screen shows "unverified".
- **Google**: create a Cloud project with an External, "In production", unverified Desktop
  client. Users see the unverified-app screen, and there is a lifetime cap of 100 new users.
  The 7-day token expiry applies only in "Testing". Verification is needed only for wider
  distribution.
