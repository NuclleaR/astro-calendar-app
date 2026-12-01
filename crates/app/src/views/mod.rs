//! The main window (plan.md `views/`). It owns the store and the daemon link and re-reads the
//! store when the daemon reports a change (contracts/ipc.md).

mod accounts;
mod agenda;
mod calendars;
mod clock;
mod conflicts;
mod event_details;
mod event_dialog;
mod month;
mod prompts;
mod settings;
mod time_grid;
mod toolbar;

pub use clock::Clock;

use std::collections::HashMap;

use astro_core::ipc::{AccountErrorReason, Command, Notice};
use astro_core::model::{
    Account, Calendar, ChangeState, Event, Language, PendingChange, Provider, SyncState,
    TimeFormat, ViewKind, cache_window,
};
use astro_core::store::{DEFAULT_WEEK_START, Store};
use gpui_kit::component::color_picker::ColorPickerState;
use gpui_kit::component::{ActiveTheme, Theme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    QuitMode, Render, Rgba, Styled, Subscription, TestSupportExt, Window, div, rgb,
};
use jiff::civil::{Date, Weekday};

use crate::daemon_link::{DaemonLink, LinkEvent, LinkEvents};
use crate::i18n;
use crate::layout::{self, Period};

/// Ends the app when its last window closes, on every system (FR-044, SC-009). `quit` is
/// `App::quit` in the app and a probe in tests.
pub fn quit_with_last_window(cx: &mut App, quit: impl Fn(&mut App) + 'static) {
    // macOS keeps an app without windows by default; this app must end with its window.
    cx.set_quit_mode(QuitMode::Explicit);
    cx.on_window_closed(move |cx, _| {
        if cx.windows().is_empty() {
            quit(cx);
        }
    })
    .detach();
}

/// The state of a `FetchRange` request (FR-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeState {
    Loading,
    Unavailable,
}

/// The last failed account connection, shown in the accounts panel (FR-006).
#[derive(Debug, Clone)]
struct AccountProblem {
    account_id: Option<i64>,
    reason: AccountErrorReason,
    detail: String,
}

pub struct CalendarApp {
    store: Store,
    link: DaemonLink,
    connected: bool,
    clock: Clock,
    view: ViewKind,
    anchor: Date,
    language: Language,
    time_format: TimeFormat,
    week_start: Weekday,
    accounts: Vec<Account>,
    /// SyncState per account, in the order of `accounts` (FR-027).
    sync_states: Vec<(i64, SyncState)>,
    /// Whether the sync on window open was asked for (FR-025).
    synced_on_open: bool,
    calendars: Vec<Calendar>,
    /// Events of the current day, week or month period.
    events: Vec<Event>,
    agenda: agenda::Agenda,
    ranges: HashMap<(Date, Date), RangeState>,
    account_problem: Option<AccountProblem>,
    grid: time_grid::GridState,
    settings_open: bool,
    /// One color picker per calendar, with its change subscription (FR-012).
    pickers: HashMap<i64, (Entity<ColorPickerState>, Subscription)>,
    /// The account whose disconnect waits for confirmation (FR-007).
    confirm_disconnect: Option<i64>,
    /// Event details or the event form, in place of the calendar body.
    panel: Option<event_dialog::EventPanel>,
    /// A question before a change (FR-016, FR-017, FR-037).
    prompt: Option<prompts::Prompt>,
    /// Changes in conflict and changes the provider refused (FR-033).
    conflicts: Vec<PendingChange>,
    failed: Vec<PendingChange>,
    /// Keeps the theme in step with the system appearance (FR-043).
    _appearance: Subscription,
}

impl CalendarApp {
    /// Builds the main view and starts forwarding link events to it.
    pub fn new(
        store: Store,
        link: DaemonLink,
        events: LinkEvents,
        clock: Clock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // FR-043: light or dark like the system, now and after every change.
        Theme::sync_system_appearance(Some(window), cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |app, window, cx| app.on_link_event(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let language = i18n::language(store.language().ok().flatten(), i18n::system_language());
        i18n::apply(language);
        let time_format = i18n::time_format(store.time_format().ok().flatten(), language);
        let week_start = store.week_start().unwrap_or(DEFAULT_WEEK_START);
        let view = store.last_view().ok().flatten().unwrap_or(ViewKind::Week);
        let today = clock.today();
        let mut app = CalendarApp {
            store,
            link,
            connected: false,
            clock,
            view,
            anchor: today,
            language,
            time_format,
            week_start,
            accounts: Vec::new(),
            sync_states: Vec::new(),
            synced_on_open: false,
            calendars: Vec::new(),
            events: Vec::new(),
            agenda: agenda::Agenda::new(today),
            ranges: HashMap::new(),
            account_problem: None,
            grid: time_grid::GridState::default(),
            settings_open: false,
            pickers: HashMap::new(),
            confirm_disconnect: None,
            panel: None,
            prompt: None,
            conflicts: Vec::new(),
            failed: Vec::new(),
            _appearance: appearance,
        };
        app.reload();
        app
    }

    pub fn view(&self) -> ViewKind {
        self.view
    }

    pub fn anchor(&self) -> Date {
        self.anchor
    }

    pub fn link(&self) -> &DaemonLink {
        &self.link
    }

    /// Whether the daemon handshake finished.
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// The color picker of a calendar, once the sidebar has been drawn.
    pub fn color_picker(&self, calendar_id: i64) -> Option<Entity<ColorPickerState>> {
        self.pickers
            .get(&calendar_id)
            .map(|(state, _)| state.clone())
    }

    fn period(&self) -> Period {
        layout::period(self.view, self.anchor, self.week_start)
    }

    fn on_link_event(&mut self, event: LinkEvent, window: &mut Window, cx: &mut Context<Self>) {
        match &event {
            LinkEvent::Connected => {
                self.connected = true;
                // FR-025: opening the window syncs every account, once per window.
                if !self.synced_on_open && self.link.send(&Command::SyncNow).is_ok() {
                    self.synced_on_open = true;
                }
                // Ask again for ranges that failed while the daemon was away.
                self.ranges
                    .retain(|_, state| *state != RangeState::Unavailable);
            }
            LinkEvent::Disconnected => self.connected = false,
            // Tray "Quit" (FR-044): closing the window ends the app.
            LinkEvent::Notice(Notice::Quit) => {
                window.remove_window();
                return;
            }
            // Tray "Open calendar" while the app runs (FR-044).
            LinkEvent::Notice(Notice::ShowWindow) => window.activate_window(),
            LinkEvent::Notice(notice) => self.on_notice(notice),
        }
        if event.reloads_store() {
            self.reload();
        }
        cx.notify();
    }

    fn on_notice(&mut self, notice: &Notice) {
        match notice {
            Notice::RangeReady { start, end } => {
                self.ranges.remove(&(*start, *end));
            }
            Notice::RangeUnavailable { start, end, .. } => {
                self.ranges.insert((*start, *end), RangeState::Unavailable);
            }
            Notice::AccountConnected { .. } => self.account_problem = None,
            Notice::AccountError {
                account_id,
                reason,
                detail,
                ..
            } => {
                self.account_problem = Some(AccountProblem {
                    account_id: *account_id,
                    reason: *reason,
                    detail: detail.clone(),
                });
            }
            _ => {}
        }
    }

    /// Re-reads accounts, calendars and the events of what is on screen.
    fn reload(&mut self) {
        match (self.store.accounts(), self.store.calendars()) {
            (Ok(accounts), Ok(calendars)) => {
                self.sync_states = accounts
                    .iter()
                    .map(|a| (a.id, self.store.sync_state(a.id).unwrap_or_default()))
                    .collect();
                self.accounts = accounts;
                self.calendars = calendars;
            }
            (Err(e), _) | (_, Err(e)) => eprintln!("astro-calendar: cannot read the store: {e}"),
        }
        self.conflicts = self
            .store
            .changes_in_state(ChangeState::Conflict)
            .unwrap_or_default();
        self.failed = self
            .store
            .changes_in_state(ChangeState::Failed)
            .unwrap_or_default();
        let tz = self.clock.tz().clone();
        if self.view == ViewKind::Agenda {
            self.agenda.reload(&self.store, &tz);
            for (start, end) in self.agenda.months() {
                self.ensure_range(start, end);
            }
        } else {
            let period = self.period();
            match self.store.events_in_period(period.start, period.end, &tz) {
                Ok(events) => self.events = events,
                Err(e) => eprintln!("astro-calendar: cannot read events: {e}"),
            }
            self.ensure_range(period.start, period.end);
        }
    }

    /// Asks the daemon for a period outside the local copy (FR-030).
    fn ensure_range(&mut self, start: Date, end: Date) {
        let (window_start, window_end) = cache_window(self.clock.today());
        if (start >= window_start && end <= window_end) || self.ranges.contains_key(&(start, end)) {
            return;
        }
        let state = match self.link.send(&Command::FetchRange { start, end }) {
            Ok(()) => RangeState::Loading,
            Err(_) => RangeState::Unavailable,
        };
        self.ranges.insert((start, end), state);
    }

    /// The state of the ranges that overlap `[start, end)`; unavailable wins over loading.
    fn range_state(&self, start: Date, end: Date) -> Option<RangeState> {
        let mut found = None;
        for ((s, e), state) in &self.ranges {
            if *s < end && start < *e {
                if *state == RangeState::Unavailable {
                    return Some(RangeState::Unavailable);
                }
                found = Some(*state);
            }
        }
        found
    }

    fn set_view(&mut self, view: ViewKind, cx: &mut Context<Self>) {
        self.view = view;
        self.settings_open = false;
        self.panel = None;
        self.prompt = None;
        if let Err(e) = self.store.set_last_view(view) {
            eprintln!("astro-calendar: cannot save the view: {e}");
        }
        if view == ViewKind::Agenda {
            self.agenda.reset(self.anchor);
        }
        self.reload();
        cx.notify();
    }

    fn move_to(&mut self, anchor: Date, cx: &mut Context<Self>) {
        self.anchor = anchor;
        if self.view == ViewKind::Agenda {
            self.agenda.reset(anchor);
        }
        self.reload();
        cx.notify();
    }

    fn open_day(&mut self, day: Date, cx: &mut Context<Self>) {
        self.anchor = day;
        self.set_view(ViewKind::Day, cx);
    }

    fn set_calendar_visible(&mut self, id: i64, visible: bool, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_calendar_visible(id, visible) {
            eprintln!("astro-calendar: cannot change calendar visibility: {e}");
        }
        // FR-029: the daemon re-reads visibility for reminders; it may not be running.
        self.link.send(&Command::SettingsChanged).ok();
        self.reload();
        cx.notify();
    }

    fn send_or_report(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.link.send(&command).is_err() {
            self.account_problem = Some(AccountProblem {
                account_id: None,
                reason: AccountErrorReason::Other,
                detail: i18n::text("daemon.disconnected"),
            });
        }
        cx.notify();
    }

    fn connect(&mut self, provider: Provider, cx: &mut Context<Self>) {
        self.account_problem = None;
        self.send_or_report(Command::ConnectAccount { provider }, cx);
    }

    fn reconnect(&mut self, account_id: i64, cx: &mut Context<Self>) {
        self.account_problem = None;
        self.send_or_report(Command::ReconnectAccount { account_id }, cx);
    }

    /// The effective color of a calendar (FR-012).
    fn calendar_color(&self, calendar_id: i64) -> Hsla {
        self.calendars
            .iter()
            .find(|c| c.id == calendar_id)
            .map_or_else(|| rgb(0x3366cc).into(), |c| hex_color(c.color()))
    }

    fn event_title(event: &Event) -> String {
        if event.title.trim().is_empty() {
            i18n::text("event.untitled")
        } else {
            event.title.clone()
        }
    }

    fn render_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (start, end) = if self.view == ViewKind::Agenda {
            self.agenda.loaded()
        } else {
            let period = self.period();
            (period.start, period.end)
        };
        let (key, id) = match self.range_state(start, end)? {
            RangeState::Loading => ("agenda.loading", "range-loading"),
            RangeState::Unavailable => ("agenda.not_available_offline", "range-unavailable"),
        };
        let theme = cx.theme();
        Some(
            div()
                .id(id)
                .test_support()
                .px_3()
                .py_1()
                .text_sm()
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .child(i18n::text(key))
                .into_any_element(),
        )
    }
}

/// A color as `#rrggbb` (alpha dropped).
fn to_hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(rgba.r),
        byte(rgba.g),
        byte(rgba.b)
    )
}

/// `#RRGGBB` to a color; invalid text gives the default blue.
fn hex_color(text: &str) -> Hsla {
    let value = text
        .strip_prefix('#')
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or(0x3366cc);
    rgb(value).into()
}

impl Render for CalendarApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.settings_open {
            self.render_settings(cx).into_any_element()
        } else if let Some(panel) = self.render_event_panel(window, cx) {
            panel
        } else {
            match self.view {
                ViewKind::Day | ViewKind::Week => self.render_time_grid(window, cx),
                ViewKind::Month => self.render_month(window, cx),
                ViewKind::Agenda => self.render_agenda(window, cx),
            }
        };
        let sidebar = self.render_sidebar(window, cx);
        let theme = cx.theme();
        h_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .child(self.render_toolbar(cx))
                    .children(self.render_changes(cx))
                    .children(self.render_banner(cx))
                    .child(div().flex_1().min_h_0().child(body)),
            )
    }
}
