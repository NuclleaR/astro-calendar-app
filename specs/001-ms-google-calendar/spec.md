# Feature Specification: Linux Desktop Calendar with Microsoft and Google Accounts (V1)

**Feature Branch**: `001-ms-google-calendar` (not created yet)

**Created**: 2026-11-30

**Status**: Draft

**Input**: User description: "пишемо калентар під лінукс, у мене Arch + KDE. пишемо на GPUI +
gpui-component. Microsoft is a must! перший реліз це майкрософт + гугл, в другому релізі буде
епл а далі просто якщо буде натхнення додамо чогось зручного. в V3 буде щось схоже на TODO +
Kanban борда да задач і пріоритезації зі зв'язком з івентами в канедарях" + "v4 буде Android
апка" + "має буде дуже легковісний бекграунд процес який сінкає або слухає веб хуки якщо таке
можливо"

## User Scenarios & Testing *(mandatory)*

### User Story 1 - See Microsoft calendars (Priority: P1)

The user connects one or more Microsoft accounts, work or school (Microsoft 365) and personal
(Outlook.com, Hotmail, Live), by signing in on Microsoft's own sign-in page. The app shows the
events of every calendar of those accounts in day, week, month and agenda views.

**Why this priority**: Microsoft support is the owner's hard requirement ("Microsoft is a
must"). Without it the app has no value to the owner.

**Independent Test**: Connect a Microsoft 365 work account and an Outlook.com personal account.
Compare the events in all four views with Outlook for the same period.

**Acceptance Scenarios**:

1. **Given** no connected accounts, **When** the user connects a Microsoft work account,
   **Then** the events of all its calendars appear in the day, week, month and agenda views.
2. **Given** one Microsoft account is connected, **When** the user connects a personal
   Microsoft account, **Then** the events of both accounts appear together in the same views.
3. **Given** the user's organisation requires administrator approval for third-party apps,
   **When** the user tries to connect the work account, **Then** the app explains that an
   administrator must approve the app, and no account is added.
4. **Given** connected accounts, **When** the user switches the view or moves to the previous
   or next period, **Then** the app shows the events of the new period.
5. **Given** connected accounts, **When** the user hides one calendar, **Then** its events
   disappear from all views and stay hidden after the app restarts.

---

### User Story 2 - Add Google calendars (Priority: P2)

The user connects one or more Google accounts next to the Microsoft ones. Events from all
accounts appear in one shared view, and each calendar has its own color.

**Why this priority**: Google is the second provider of the first release. It builds on the
views of User Story 1.

**Independent Test**: With a Microsoft account connected, connect two Google accounts. Check
that all events appear together and each calendar has a distinct color.

**Acceptance Scenarios**:

1. **Given** a Microsoft account is connected, **When** the user connects a Google account,
   **Then** Google and Microsoft events appear in the same views, each calendar in its own color.
2. **Given** one Google account is connected, **When** the user connects a second Google
   account, **Then** the events of both Google accounts appear.
3. **Given** several connected accounts, **When** the user disconnects one account, **Then**
   its calendars and events disappear, its stored credentials and cached data are removed from
   the device, and the other accounts keep working.

---

### User Story 3 - Create, edit and delete events (Priority: P3)

The user creates, edits and deletes events in any writable calendar of any connected account.
The changes appear in Outlook or Google Calendar.

**Why this priority**: Editing turns the app from a viewer into the owner's main calendar.

**Independent Test**: Create, edit and delete a single event and a recurring event in a
Microsoft calendar and in a Google calendar. Check each result in Outlook and Google Calendar.

**Acceptance Scenarios**:

1. **Given** a writable calendar, **When** the user creates an event with a title, start, end,
   location and description, **Then** the event appears in the app and in the provider's own
   calendar.
2. **Given** an existing event, **When** the user changes its time and saves, **Then** the
   provider's own calendar shows the new time.
3. **Given** an existing event, **When** the user deletes it and confirms, **Then** the event
   disappears from the app and from the provider's own calendar.
4. **Given** a recurring event, **When** the user edits or deletes one occurrence, **Then** the
   app offers "this occurrence", "this and following" and "entire series", and the result in the
   provider matches the choice.
5. **Given** a read-only calendar or an event the user cannot modify, **When** the user opens
   it, **Then** the app offers no create, edit or delete actions for it.

---

### User Story 4 - Handle invitations and attendees (Priority: P4)

The user answers meeting invitations and invites other people to events.

**Why this priority**: Meetings are a large part of work calendars, but the app is useful
without them.

**Independent Test**: Receive an invitation in a Microsoft and in a Google account, accept one
and decline the other. Create an event with an attendee and check that the attendee receives
the invitation.

**Acceptance Scenarios**:

1. **Given** an invitation in a connected account, **When** the user accepts or declines it,
   **Then** the provider records the response, and the organiser sees it.
2. **Given** a new or existing event in a writable calendar, **When** the user adds attendees by
   email address and saves, **Then** the provider sends them invitations.
3. **Given** an event with attendees, **When** the user opens it, **Then** the app shows the
   organiser, the attendees and the user's own response.

---

### User Story 5 - Background sync and reminders (Priority: P5)

A lightweight background process starts when the user logs in and shows an icon in the system
tray. It keeps the calendars in sync and shows desktop notifications for event reminders, also
when the main window is closed. It runs exactly as long as its tray icon: "Quit" in the tray
menu stops it and closes the main window. Closing the main window ends the window's process
and frees its memory. On Linux only in V1; on macOS and Windows the background process runs
only while the main window is open (FR-044).

**Why this priority**: It keeps the data fresh and makes reminders work without the window,
but User Stories 1–4 deliver value with sync on window open and the Sync button alone.

**Independent Test**: Close the main window. Change an event in Outlook and wait for one sync
interval. Open the app and check the change. Create an event with a reminder and check the
desktop notification with the window closed.

**Acceptance Scenarios**:

1. **Given** the user logs in to the desktop session, **When** the session starts, **Then** the
   background process starts with its tray icon and without opening the main window.
2. **Given** the main window is closed, **When** an event's reminder time comes, **Then** a
   desktop notification for the event appears.
3. **Given** default settings, **When** an event changes in Outlook or Google Calendar, **Then**
   the app shows the change within 15 minutes, with no user action.
4. **Given** the settings screen, **When** the user changes the sync interval, **Then** the
   following syncs use the new interval.
5. **Given** the main window is closed, **When** the user opens it, **Then** a sync of all
   accounts starts.
6. **Given** the main window is open, **When** the user presses the Sync button, **Then** a sync
   of all accounts starts at once, the app shows that the sync is in progress, and then shows
   the time of the last successful sync.
7. **Given** the tray icon, **When** the user chooses "Open calendar", **Then** the main window
   opens, or comes to the front if it is already open.
8. **Given** the tray icon, **When** the user chooses "Quit", **Then** the background process
   stops, the tray icon disappears and the main window closes.
9. **Given** the main window is open, **When** the user closes it, **Then** the window's process
   ends and the tray icon stays.

---

### User Story 6 - Work offline (Priority: P6)

Without a network connection the user still sees the calendars and still makes changes. The
app sends the changes when the connection returns and asks the user when a change conflicts.

**Why this priority**: It protects the user's work during network loss. The app is useful
online without it.

**Independent Test**: Disconnect the network. Create, edit and delete events. Restart the app.
Reconnect and check that every change reaches the provider. Repeat with the same event changed
in Outlook during the offline period.

**Acceptance Scenarios**:

1. **Given** events were synced before, **When** the network is unavailable, **Then** the app
   shows the saved events in all views.
2. **Given** no network, **When** the user creates, edits or deletes an event, **Then** the app
   saves the change locally, marks the event as not yet sent, and sends the change after the
   connection returns.
3. **Given** unsent changes, **When** the app or the computer restarts before the connection
   returns, **Then** the unsent changes are still there and are sent later.
4. **Given** an unsent edit, **When** the same event was changed in the provider in the
   meantime, **Then** the app shows both versions and the user chooses which to keep. Nothing is
   overwritten before the user chooses.
5. **Given** an unsent edit, **When** the same event was deleted in the provider in the
   meantime, **Then** the app tells the user, and the user chooses to keep the local version or
   accept the deletion.

---

### Edge Cases

- A provider revokes access or the sign-in expires: the app marks that account, offers to
  reconnect, and the other accounts keep working.
- A provider is unreachable or limits the number of requests during a sync: the app keeps the
  saved events, shows a sync error for that account, and tries again at the next sync.
- A calendar is removed or becomes read-only in the provider while the user has unsent changes
  for it: the app tells the user that those changes cannot be sent.
- The same meeting appears in two connected accounts (for example, the user is invited at a
  work and a personal address): the app shows it once per account.
- All-day, multi-day and overlapping events appear correctly in all four views.
- An event created in another time zone appears at the correct local time.
- The computer is asleep or off at a reminder time: the app shows the missed reminder after the
  computer resumes (FR-036).
- A calendar is hidden: its events produce no reminders (FR-029).
- Without a network, the user opens a period outside the local copy (FR-030): the app shows
  that the events of that period are not available offline.

## Requirements *(mandatory)*

### Functional Requirements

#### Accounts

- **FR-001**: Users MUST be able to connect Microsoft accounts of both kinds: work or school
  (Microsoft 365) and personal (Outlook.com, Hotmail, Live).
- **FR-002**: Users MUST be able to connect Google accounts.
- **FR-003**: Users MUST be able to connect several accounts of each provider at the same time.
- **FR-004**: The user MUST sign in on the provider's own sign-in page. The app MUST NOT ask for
  or store account passwords.
- **FR-005**: The app MUST keep account credentials in the desktop's secure credential storage.
- **FR-006**: When a provider rejects access for an account (revoked, expired, or administrator
  approval required), the app MUST show which account is affected and why, and offer to
  reconnect it. Other accounts MUST keep working.
- **FR-007**: Users MUST be able to disconnect an account. Disconnecting MUST remove that
  account's calendars, cached events, unsent changes and stored credentials from the device.

#### Calendars and views

- **FR-008**: The app MUST show every calendar that the provider lists for a connected account.
- **FR-009**: The app MUST show events from all connected accounts together in one view.
- **FR-010**: The app MUST offer day, week, month and agenda (list) views. Users MUST be able to
  switch between them and move to the previous and next period.
- **FR-011**: Users MUST be able to show or hide each calendar individually. A hidden calendar's
  events MUST NOT appear in any view. The setting MUST persist across restarts.
- **FR-012**: Each calendar MUST appear in its own color in all views. By default the app MUST
  use the calendar's color from the provider. Users MUST be able to override the color in the
  app. The override MUST persist across restarts and MUST NOT change the color in the provider.
- **FR-013**: The app MUST show all-day, multi-day and overlapping events correctly in all views.
- **FR-039**: The agenda view MUST be one endless list that scrolls in both directions from the
  selected day and loads more days as the user scrolls. It MUST show only days with events.
  Previous and next MUST move by one month; Today MUST scroll to today. Beyond the local copy
  (FR-030) the events MUST be loaded from the provider, or shown as not available offline.
- **FR-040**: The app MUST offer English and Ukrainian. Until the user chooses a language in the
  settings, the app MUST use Ukrainian when the system language is Ukrainian and English
  otherwise.
- **FR-041**: The settings MUST include the first day of the week (default Monday) and 12- or
  24-hour time. Until the user chooses, Ukrainian uses 24-hour time and English uses 12-hour time.
- **FR-042**: The app MUST open in the view (day, week, month or agenda) that the user used last.
- **FR-043**: The app MUST use the system's light or dark appearance, at start and whenever the
  system appearance changes.

#### Events

- **FR-014**: Users MUST be able to create an event in any writable calendar with a title,
  start, end, all-day flag, location, description, recurrence and attendees.
- **FR-015**: Users MUST be able to edit and delete events they are allowed to modify. The app
  MUST NOT offer these actions for read-only calendars and events.
- **FR-016**: The app MUST ask for confirmation before it deletes an event.
- **FR-017**: For a recurring event, edit and delete MUST offer three choices: "this
  occurrence", "this and following" and "entire series".
- **FR-018**: When online, the app MUST send each change to the provider at once, without
  waiting for the next scheduled sync.
- **FR-037**: When the user chooses "this and following" and later occurrences of the series
  have individual changes, the app MUST warn that those changes will be lost and MUST continue
  only after the user confirms.

#### Invitations

- **FR-019**: Users MUST be able to accept or decline an invitation. The provider MUST receive
  the response.
- **FR-020**: Users MUST be able to add attendees to an event by email address. The provider
  sends the invitations.
- **FR-021**: The event details MUST show the organiser, the attendees and the user's own
  response.

#### Background sync

- **FR-022**: On Linux, a background process MUST start when the user logs in to the desktop
  session, MUST show an icon in the system tray, and MUST keep running when the main window is
  closed. It MUST run exactly as long as its tray icon is shown.
- **FR-044**: The tray menu MUST offer "Open calendar" (opens the main window, or brings it to
  the front) and "Quit" (stops the background process, removes the tray icon and closes the
  main window). A left click on the tray icon MUST do what "Open calendar" does; the right
  mouse button opens the menu. Closing the main window MUST end the window's process. In V1, macOS and Windows
  have no tray: there the background process MUST stop when the main window closes. The same
  applies to a Linux desktop without a system tray: the background process never runs without
  a visible tray icon or window.
- **FR-023**: The background process MUST sync all connected accounts at a fixed interval. The
  user MUST be able to change the interval in settings. The default interval MUST be 15 minutes.
- **FR-024**: Each sync MUST request only what changed since the previous sync, where the
  provider supports it.
- **FR-025**: Opening the main window MUST start a sync of all accounts.
- **FR-026**: The main window MUST have a Sync button that starts a sync of all accounts at
  once.
- **FR-027**: The app MUST show when a sync is in progress, the time of the last successful
  sync, and any sync error per account.
- **FR-028**: Between syncs the background process MUST stay idle and wake only for scheduled
  syncs and reminders.

#### Reminders

- **FR-029**: The background process MUST show a desktop notification for each event reminder
  at the reminder time set on the event, also when the main window is closed (on Linux; on
  macOS and Windows in V1 only while the window is open, FR-044). Events of hidden calendars
  MUST NOT produce reminders.
- **FR-036**: Reminders that came due while the computer was asleep or off, or while the
  background process was not running, MUST be shown after it resumes, each one once.

#### Offline work

- **FR-030**: The app MUST keep a local copy of the events of all connected calendars from
  three months before today to three months after today, and show it when the network is
  unavailable. Events outside this window MUST be loaded from the provider when the user opens
  that period.
- **FR-031**: Changes made without a network MUST be saved locally and sent in their original
  order after the connection returns. They MUST survive app and computer restarts.
- **FR-032**: The app MUST mark events whose changes are not yet sent.
- **FR-033**: When an unsent change conflicts with a change made in the provider (edited or
  deleted there), the app MUST show both versions and let the user choose. The app MUST NOT
  overwrite or drop either version before the user chooses.
- **FR-038**: A recurring event created without a network MUST appear as its first occurrence
  only, marked as not yet sent, until the provider accepts it. After that the app shows all
  occurrences that the provider reports.

#### Platform

- **FR-034**: The app MUST run on Linux desktops. The reference environment is Arch Linux with
  KDE Plasma. Linux is the primary platform: every acceptance scenario MUST pass there.
- **FR-035**: Each V1 release MUST also provide builds for macOS and Windows. In V1 these builds
  MUST start and show the calendars of connected accounts. Full acceptance testing on macOS and
  Windows comes in a later release. The owner paused these builds on 2026-12-01.

### Key Entities *(include if feature involves data)*

- **Account**: one connected provider account. Attributes: provider (Microsoft or Google),
  kind (work/school or personal, for Microsoft), display name, connection status.
- **Calendar**: a calendar that belongs to one account. Attributes: name, color, visible or
  hidden, writable or read-only.
- **Event**: an item in one calendar. Attributes: title, start, end, all-day flag, time zone,
  location, description, recurrence, organiser, attendees, the user's response, reminders,
  sync status (synced, not yet sent, in conflict).
- **Attendee**: a person invited to an event. Attributes: email address, name, response.
- **Pending Change**: a create, edit or delete made in the app and not yet accepted by the
  provider. Attributes: target event, change, time made, order, state.
- **Conflict**: a pending change that clashes with a provider change. It holds both versions
  until the user chooses.
- **Sync State**: per account. Attributes: time of the last successful sync, last error, the
  marker the provider uses to report changes since the previous sync.
- **Settings**: sync interval, calendar visibility, calendar color overrides.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The owner connects a Microsoft work account, a Microsoft personal account and a
  Google account at the same time and sees all their events together in each of the four views.
- **SC-002**: For any synced period, the app shows the same events as Outlook and Google
  Calendar, with the same titles, times, locations and attendees.
- **SC-003**: With default settings, a change made in Outlook or Google Calendar appears in the
  app within 15 minutes, with no user action.
- **SC-004**: After the user opens the main window or presses Sync, changes made elsewhere
  appear as soon as that sync finishes, without waiting for the scheduled sync.
- **SC-005**: 100% of changes made in the app reach the provider or are shown to the user as a
  conflict. No change is lost or silently overwritten, including across offline periods and
  restarts.
- **SC-006**: Between syncs the background process wakes only for scheduled syncs and
  reminders. Its memory limit is set with the owner during planning (see Assumptions).
- **SC-007**: Every reminder that FR-029 requires appears as a desktop notification while the
  user is logged in, including when the main window is closed (Linux).
- **SC-009**: After the main window closes, no window process remains; only the background
  process with its tray icon runs (Linux), or nothing runs (macOS, Windows).
- **SC-008**: Each V1 release has builds for Linux, macOS and Windows. On macOS and Windows the
  build starts, connects an account and shows its calendars. (Paused with FR-035.)

## Assumptions

### Decisions made by the owner

- Target platforms: Linux desktop as the primary platform (the owner's work environment,
  Arch Linux with KDE Plasma). macOS (the owner uses it at times) and Windows (family members use
  it) get builds from V1 on, with full testing later.
- Builds for all three systems come from CI (GitHub Actions) in the repository
  `github.com/NuclleaR/astro-calendar-app`.
- Code signing for macOS and Windows is decided before the first release.
- UI toolkit: GPUI with gpui-component. The owner chose and approved it (constitution,
  Principle II). This spec does not depend on it; `/speckit-plan` applies it.
- V1 learns about changes by periodic polling. Webhooks are a possible later improvement.
- Default sync interval: 15 minutes, changeable in settings. Sync also runs when the main window
  opens and when the user presses Sync.
- Offline: cached events plus a queue of unsent changes. Conflicts are resolved by the user.
- The local copy covers three months back and three months forward from today.
- Hidden calendars produce no reminders.
- Calendar colors come from the provider, with an override in the app.
- The memory limit of the background process is decided with the owner during
  `/speckit-plan` or implementation, not in this spec.
- 2026-12-01: the background process owns a tray icon and lives exactly as long as it; "Quit"
  in the tray stops it and closes the window; closing the window ends the window's process
  (measured: about 12 MB for the background process, about 277 MB for the open window, debug
  builds). Tray on Linux only in V1; on macOS and Windows the background process stops with the
  window (FR-022, FR-044).

### Defaults confirmed by the owner on 2026-11-30

- Event times appear in the computer's time zone. New events use the computer's time zone.
- Reminder times come from the event as stored in the provider. For Google only
  notification-type reminders count; Google itself sends email-type reminders.
- Deleting an event asks for confirmation (FR-016).
- Disconnecting an account removes its local data and credentials (FR-007).
- The sync status shows the time of the last successful sync (FR-027).
- Events with unsent changes are marked (FR-032).
- Without a network, a period outside the local copy shows "not available offline".
- Missed reminders are shown after the computer resumes, with no cut-off (FR-036).
- "This and following" warns before it drops individual changes of later occurrences (FR-037).
- A recurring event created offline shows its first occurrence only until it is sent (FR-038).
- The agenda is an endless list of days with events; previous and next move by a month (FR-039).
- UI languages: English and Ukrainian, chosen in settings, by default from the system (FR-040).
- First day of the week and 12/24-hour time are settings; defaults: Monday, and 24-hour time
  for Ukrainian, 12-hour time for English (FR-041).
- The app reopens the view used last (FR-042).
- Light or dark theme follows the system (FR-043).

### Dependencies

- The owner registers the app with Microsoft and with Google to let users sign in.
- Google shows a warning screen for apps that Google has not verified, and limits such apps to
  a list of test users, until Google verifies the app.
- An organisation's Microsoft 365 administrator can block users from approving third-party
  apps. Then the administrator must approve the app before a work account connects.

### Out of scope for V1 (roadmap)

- V2: Apple (iCloud) calendars.
- V3: tasks: a TODO list and a Kanban board with prioritisation, linked to calendar events.
- V4: an Android app. The constitution allows desktop only, so V4 needs a constitution
  amendment first.
- After V2: other convenience features "when inspiration comes".
- Full acceptance testing and platform polish on macOS and Windows.
- Push updates through webhooks and a hosted server.
- Event search.
- A "Join" button for Teams or Meet meeting links.
