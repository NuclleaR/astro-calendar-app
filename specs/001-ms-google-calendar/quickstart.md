# Quickstart: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Date**: 2026-11-30 | **Plan**: [plan.md](plan.md) | **Spec**: [spec.md](spec.md)

This guide proves the feature end to end on the reference environment (Arch Linux, KDE Plasma
6). It references the spec's acceptance scenarios instead of repeating them.

## 1. Prerequisites

- Rust stable, 1.92 or newer (`rustup update stable`).
- Arch packages (to be verified on the first build, research R1):
  `base-devel clang cmake pkgconf fontconfig wayland libxkbcommon libxkbcommon-x11 libxcb
  vulkan-icd-loader xdg-desktop-portal dbus`, plus the Vulkan driver for your GPU
  (`vulkan-radeon`, `vulkan-intel` or `nvidia-utils`).
- KWallet enabled in Plasma (provides the Secret Service).
- A Microsoft 365 work account, an Outlook.com personal account and two Google accounts for the
  checks below.

## 2. One-time provider registration (owner)

**Microsoft** (research R6, "Provider setup facts"):
1. Create a free Azure account. It gives an Entra tenant.
2. Open entra.microsoft.com → App registrations → New. Choose "Any Entra ID tenant + Personal
   Microsoft accounts".
3. In the manifest, add the redirect URI `http://127.0.0.1` to the public client
   (`publicClient.redirectUris`). Create no secret.
4. Under API permissions, add the delegated `User.Read`, `Calendars.ReadWrite` and
   `offline_access` permissions.
5. Copy the Application (client) ID.
6. For a work account, ask the tenant admin to grant consent if sign-in reports "admin approval
   required".

**Google**:
1. Create a Google Cloud project and enable the Google Calendar API.
2. In Google Auth Platform, set Audience to External and publish the app ("In production").
3. Under Data Access, add `openid`, `email`, `calendar.calendarlist.readonly` and
   `calendar.events`.
4. Create an OAuth client of type "Desktop app". Copy the client ID and the secret; the secret
   is shown only once.

## 3. Build and test

Copy `.env.example` to `.env` in the repository root (git ignores `.env`) and fill in the client
IDs from step 2:

```bash
ASTRO_MS_CLIENT_ID=...
ASTRO_GOOGLE_CLIENT_ID=...
ASTRO_GOOGLE_CLIENT_SECRET=...
```

`crates/daemon/build.rs` compiles them in. A variable set in the environment wins over `.env`
(CI uses repository secrets this way).

```bash
cargo build --workspace                # or: just build
cargo test --workspace                 # or: just test; all tests must pass (constitution, Principle I)
just check                             # formatting, clippy and tests, as in CI
```

Expected result: the build succeeds and the test suite is green. Without the variables the build
still succeeds, but the app reports that the provider is not configured.

## 4. Run

```bash
cargo run -p astro-daemon              # first start writes ~/.config/autostart/astro-daemon.desktop
cargo run -p astro-calendar            # starts the daemon itself if it is not running
just run                               # builds both binaries, then starts the app
```

## 5. Validation scenarios

Run them on Linux. Each one maps to the spec.

| # | Scenario | Spec | Expected outcome |
|---|----------|------|------------------|
| 1 | Connect the work account, then the personal Microsoft account | US1 1–2, SC-001 | Events of both appear in day, week, month, agenda; they match Outlook (SC-002) |
| 2 | Connect a work account in a tenant that blocks user consent | US1 3 | Clear "administrator approval required" message, no account added |
| 3 | Hide a calendar, restart the app | US1 5, FR-011 | Its events stay hidden; it produces no reminders |
| 4 | Connect two Google accounts | US2 1–2 | All events together; each calendar in its provider color |
| 5 | Override a calendar color, restart | FR-012 | Override kept; color in Google/Outlook unchanged |
| 6 | Disconnect one account | US2 3, FR-007 | Its calendars vanish; its token is gone from KWallet; others keep working |
| 7 | Create, move, delete a single event in a Microsoft and a Google calendar | US3 1–3 | Changes appear in Outlook / Google Calendar; delete asks first |
| 8 | Edit one occurrence, "this and following", and the series | US3 4, FR-037 | Results match the choice in the provider; a warning appears when later occurrences have own changes |
| 9 | Open a read-only calendar's event | US3 5 | No edit or delete actions |
| 10 | Accept one invitation, decline another; invite an attendee | US4 | Organiser sees the responses; attendee gets an invitation |
| 11 | Log out and in; close the window; change an event in Outlook | US5 1–3, SC-003 | Daemon runs after login; the change shows within 15 minutes |
| 12 | Set the interval, press Sync, reopen the window | US5 4–6 | New interval used; sync status and last-sync time shown |
| 13 | Event with a 1-minute reminder, window closed | US5 2, SC-007 | Plasma notification appears |
| 14 | Suspend over a reminder time, then resume | FR-036 | The missed reminder appears once, at the latest at the next scheduled wake |
| 15 | Go offline; create, edit, delete; restart; reconnect | US6 1–3, SC-005 | Changes marked pending, survive restart, reach the provider |
| 16 | Offline edit + edit of the same event in Outlook | US6 4–5, FR-033 | Both versions shown; nothing overwritten until a choice |
| 17 | Offline, open a month 6 months ahead | FR-030 | "Not available offline"; online it loads |
| 18 | Create a recurring event offline | FR-038 | Only the first occurrence, marked pending; all occurrences after sync |
| 19 | Download the macOS and Windows CI artifacts; start them (paused: no such builds since 2026-12-01) | FR-035, SC-008 | The app starts, connects an account and shows its calendars |
| 20 | Measure the daemon's resident memory after the first sync | R16 | Number reported to the owner, who sets the budget |
| 21 | Switch Plasma between light and dark while the window is open; restart the app | FR-043 | The app follows at once and starts in the current system appearance |
| 22 | Scroll the agenda far forward and back; press Previous, Next, Today | FR-039 | More days load at both ends; only days with events; Previous/Next jump a month |
| 23 | Change language, 12/24-hour time and first day of the week; switch views; restart | FR-040 … FR-042 | Texts, times and week start change at once; the app reopens in the last view |
| 24 | Open the app, close its window, check `ps` and the Plasma tray | FR-044, SC-009 | No `astro-calendar` process; `astro-daemon` runs and its tray icon shows |
| 25 | Left-click the tray icon twice; right-click it and choose "Open calendar"; then "Quit" | FR-044 | The left click and "Open calendar" open one window and bring it to the front; the right click shows the menu; "Quit" removes the icon, closes the window, and no `astro-` process is left |
| 26 | On macOS or Windows: open and close the app | FR-044 | No `astro-` process is left after the window closes |
