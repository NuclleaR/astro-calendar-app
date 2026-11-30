# Contract: App ↔ Daemon IPC

**Transport**: `interprocess` local socket (research R12): a Unix socket on Linux/macOS, a
named pipe on Windows. The name contains the OS user name, so each user has their own daemon.

**Framing**: UTF-8 JSON, one message per line (`\n`). Every message has a `type` field. Unknown
types are ignored and logged, so the app and the daemon can differ by one version.

**Connection**: the app connects at start. If the connection fails, it starts the daemon binary
(at most one start at a time) and retries every second for as long as the app runs, so it also
reconnects after a daemon restart. The daemon pushes events to every connected app until the app
disconnects. The data itself stays in SQLite; IPC carries commands and notices only.

## Commands (app → daemon)

| type | fields | effect | reply |
|------|--------|--------|-------|
| `Hello` | `version` | handshake | `Welcome { version }` |
| `SyncNow` | — | sync all accounts at once (FR-025, FR-026) | `SyncStarted` per account, then `SyncFinished` |
| `ConnectAccount` | `provider`: `microsoft` \| `google` | runs OAuth (R6): opens the browser, waits for the redirect | `AccountConnected` or `AccountError` |
| `ReconnectAccount` | `account_id` | OAuth again for an existing account (FR-006) | as above |
| `DisconnectAccount` | `account_id` | removes the account, its data and its refresh token (FR-007) | `AccountRemoved` |
| `ChangesQueued` | — | the app wrote PendingChange rows; send them now (FR-018) | `DataChanged` after each accepted change |
| `ResolveConflict` | `pending_change_id`, `keep`: `mine` \| `theirs` | FR-033 | `DataChanged` |
| `FetchRange` | `start`, `end` (civil dates) | load events outside the window (FR-030) | `RangeReady { start, end }` or `RangeUnavailable { start, end, reason }` |
| `SettingsChanged` | — | re-read settings (sync interval, FR-023; visibility, FR-029) | — |

## Events (daemon → app)

| type | fields | meaning |
|------|--------|---------|
| `Welcome` | `version` | handshake reply |
| `SyncStarted` | `account_id` | FR-027 "sync in progress" |
| `SyncFinished` | `account_id`, `ok`, `error?` | FR-027; on `ok` the app re-reads the last success time |
| `DataChanged` | — | re-read the store |
| `AccountConnected` | `account_id` | |
| `AccountError` | `provider` or `account_id`, `reason`: `cancelled` \| `consent_required` \| `missing_scopes` \| `network` \| `not_configured` (build has no client ID) \| `other`, `detail` | FR-006, spec US1 scenario 3 |
| `AccountRemoved` | `account_id` | |
| `RangeReady` / `RangeUnavailable` | `start`, `end`, `reason?` | FR-030 |
| `ShowWindow` | — | tray "Open calendar" while the app runs: bring the window to the front (FR-044) |
| `Quit` | — | tray "Quit": the app closes its window and exits; the daemon exits next (FR-044) |

## Rules

- Commands are idempotent where possible. A second `SyncNow` during a sync is folded into it.
- The app never talks to Microsoft or Google itself (research R2).
- With a tray icon (Linux), the daemon keeps working with no app connected, until "Quit".
  Without a tray (macOS, Windows, a Linux desktop without a tray) it exits when the last app
  disconnects (FR-044, research R17).
- The app exits when its window closes; the daemon is not told, it only sees the disconnect.
- After `Quit`, the app neither reconnects nor starts the daemon again.
