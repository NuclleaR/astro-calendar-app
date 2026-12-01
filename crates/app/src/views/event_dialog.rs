//! The event details and the event form (FR-014 … FR-017, FR-020, FR-021). Both open in place
//! of the calendar body, like the settings. Every change goes through the pending-change queue
//! (`astro_core::store`), then `ChangesQueued` asks the daemon to send it at once (FR-018).

use astro_core::ipc::Command;
use astro_core::model::{
    ChangeScope, Event, EventDraft, EventKind, EventTime, ModelError, Repeat, validate_email,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::time_field::TimePrecision;
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Styled, TestSupportExt, Window, div,
};
use jiff::ToSpan;
use jiff::civil::{DateTime, Time};

use super::CalendarApp;
use super::prompts::{Pending, Prompt};
use crate::i18n;

const REPEATS: [(Option<Repeat>, &str, &str); 5] = [
    (None, "event-repeat-none", "event.repeat.none"),
    (
        Some(Repeat::Daily),
        "event-repeat-daily",
        "event.repeat.daily",
    ),
    (
        Some(Repeat::Weekly),
        "event-repeat-weekly",
        "event.repeat.weekly",
    ),
    (
        Some(Repeat::Monthly),
        "event-repeat-monthly",
        "event.repeat.monthly",
    ),
    (
        Some(Repeat::Yearly),
        "event-repeat-yearly",
        "event.repeat.yearly",
    ),
];

/// What the main area shows instead of the calendar.
pub(super) enum EventPanel {
    Details(i64),
    Editor(Box<EventEditor>),
    /// The conflict of this pending change (FR-033).
    Conflict(i64),
}

/// The fields of the event form.
pub(super) struct EventEditor {
    /// `None` for a new event.
    event: Option<Event>,
    calendar_id: Option<i64>,
    title: Entity<InputState>,
    location: Entity<InputState>,
    description: Entity<TextareaState>,
    attendees: Entity<InputState>,
    start: Entity<DatePickerState>,
    end: Entity<DatePickerState>,
    all_day: bool,
    repeat: Option<Repeat>,
    error: Option<String>,
}

/// A date picker for a local day and time, or a day only.
fn picker(
    value: DateTime,
    with_time: bool,
    window: &mut Window,
    cx: &mut Context<CalendarApp>,
) -> Entity<DatePickerState> {
    cx.new(|cx| {
        let mut state = DatePickerState::new(window, cx);
        if with_time {
            state = state.time_precision(TimePrecision::Minute);
        }
        state.set_date_time(value, window, cx);
        state
    })
}

fn text_input(
    value: &str,
    window: &mut Window,
    cx: &mut Context<CalendarApp>,
) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| InputState::new(window, cx).default_value(value))
}

/// Email addresses from the guests field: separated by commas, semicolons or spaces.
pub fn parse_attendees(text: &str) -> Vec<String> {
    let mut emails: Vec<String> = Vec::new();
    for email in text
        .split([',', ';', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        if !emails.iter().any(|e| e.eq_ignore_ascii_case(email)) {
            emails.push(email.to_owned());
        }
    }
    emails
}

impl CalendarApp {
    /// Shows the details of an event (a click on it in any view).
    pub fn open_event(&mut self, event_id: i64, _window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.prompt = None;
        self.panel = Some(EventPanel::Details(event_id));
        cx.notify();
    }

    /// Opens the form for a new event at the next full hour of the shown day (FR-014).
    pub fn new_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.clock.now();
        let day = self.anchor;
        let hour = if day == now.date() {
            (now.hour() + 1).min(23)
        } else {
            9
        };
        let start = day.to_datetime(Time::constant(hour, 0, 0, 0));
        let end = start.checked_add(1.hour()).unwrap_or(start);
        let calendar_id = self
            .calendars
            .iter()
            .find(|c| c.writable && c.visible)
            .or_else(|| self.calendars.iter().find(|c| c.writable))
            .map(|c| c.id);
        let editor = EventEditor {
            event: None,
            calendar_id,
            title: text_input("", window, cx),
            location: text_input("", window, cx),
            description: cx.new(|cx| TextareaState::new(window, cx)),
            attendees: text_input("", window, cx),
            start: picker(start, true, window, cx),
            end: picker(end, true, window, cx),
            all_day: false,
            repeat: None,
            error: calendar_id
                .is_none()
                .then(|| i18n::text("event.no_writable_calendar")),
        };
        self.settings_open = false;
        self.prompt = None;
        self.panel = Some(EventPanel::Editor(Box::new(editor)));
        cx.notify();
    }

    /// Opens the form for an existing event.
    fn edit_event(&mut self, event_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(Some(event)) = self.store.event(event_id) else {
            return;
        };
        let attendees = self.store.attendees(event_id).unwrap_or_default();
        let draft = EventDraft::from_event(&event, &attendees);
        let tz = self.clock.tz().clone();
        let local = |time: &EventTime, end: bool| match time {
            EventTime::At(ts) => tz.to_datetime(*ts),
            // All-day ends are exclusive; the form shows the last day.
            EventTime::Date(day) => {
                let day = if end {
                    day.yesterday().unwrap_or(*day)
                } else {
                    *day
                };
                day.to_datetime(Time::midnight())
            }
        };
        let (start, end) = (local(&event.start, false), local(&event.end, true));
        let description = draft.description.clone();
        let editor = EventEditor {
            calendar_id: Some(event.calendar_id),
            title: text_input(&draft.title, window, cx),
            location: text_input(&draft.location, window, cx),
            description: cx.new(|cx| TextareaState::new(window, cx).default_value(description)),
            attendees: text_input(&draft.attendees.join(", "), window, cx),
            start: picker(start, !event.all_day, window, cx),
            end: picker(end, !event.all_day, window, cx),
            all_day: event.all_day,
            repeat: None,
            error: None,
            event: Some(event),
        };
        self.prompt = None;
        self.panel = Some(EventPanel::Editor(Box::new(editor)));
        cx.notify();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.panel = None;
        self.prompt = None;
        cx.notify();
    }

    fn set_all_day(&mut self, all_day: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(EventPanel::Editor(editor)) = &mut self.panel else {
            return;
        };
        if editor.all_day == all_day {
            return;
        }
        let value = |state: &Entity<DatePickerState>, cx: &Context<Self>| {
            state.read(cx).date_time().start()
        };
        let start = value(&editor.start, cx);
        let end = value(&editor.end, cx);
        let (Some(start), Some(end)) = (start, end) else {
            return;
        };
        let (start, end) = if all_day {
            (
                start.date().to_datetime(Time::midnight()),
                end.date().to_datetime(Time::midnight()),
            )
        } else {
            let nine = start.date().to_datetime(Time::constant(9, 0, 0, 0));
            (nine, nine.checked_add(1.hour()).unwrap_or(nine))
        };
        editor.all_day = all_day;
        editor.start = picker(start, !all_day, window, cx);
        editor.end = picker(end, !all_day, window, cx);
        cx.notify();
    }

    /// The draft the form describes, or the reason it is not valid.
    fn editor_draft(&self, editor: &EventEditor, cx: &Context<Self>) -> Result<EventDraft, String> {
        let tz = self.clock.tz();
        let read = |state: &Entity<DatePickerState>| state.read(cx).date_time().start();
        let (Some(start), Some(end)) = (read(&editor.start), read(&editor.end)) else {
            return Err(i18n::text("event.invalid_times"));
        };
        let (start, end) = if editor.all_day {
            let last = end.date();
            let end = last.tomorrow().unwrap_or(last);
            (EventTime::Date(start.date()), EventTime::Date(end))
        } else {
            let instant = |dt: DateTime| {
                tz.to_timestamp(dt)
                    .map(EventTime::At)
                    .map_err(|_| i18n::text("event.invalid_times"))
            };
            (instant(start)?, instant(end)?)
        };
        let attendees = parse_attendees(&editor.attendees.read(cx).value());
        for email in &attendees {
            if validate_email(email).is_err() {
                return Err(
                    rust_i18n::t!("event.invalid_email", email = email.clone()).into_owned()
                );
            }
        }
        let draft = EventDraft {
            title: editor.title.read(cx).value().trim().to_owned(),
            all_day: editor.all_day,
            start,
            end,
            time_zone: (!editor.all_day)
                .then(|| tz.iana_name().map(str::to_owned))
                .flatten(),
            location: editor.location.read(cx).value().trim().to_owned(),
            description: editor.description.read(cx).value().to_string(),
            repeat: if editor.event.is_none() {
                editor.repeat
            } else {
                None
            },
            attendees,
        };
        match draft.validate() {
            Ok(()) => Ok(draft),
            Err(ModelError::InvalidEmail(email)) => {
                Err(rust_i18n::t!("event.invalid_email", email = email).into_owned())
            }
            Err(_) => Err(i18n::text("event.invalid_times")),
        }
    }

    /// Save in the form: a new event is queued at once; a recurring event asks for the scope
    /// first (FR-017).
    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(EventPanel::Editor(editor)) = &self.panel else {
            return;
        };
        let draft = match self.editor_draft(editor, cx) {
            Ok(draft) => draft,
            Err(error) => {
                if let Some(EventPanel::Editor(editor)) = &mut self.panel {
                    editor.error = Some(error);
                }
                cx.notify();
                return;
            }
        };
        match &editor.event {
            None => {
                let Some(calendar_id) = editor.calendar_id else {
                    return;
                };
                let result = self.store.queue_create(calendar_id, &draft).map(|_| ());
                self.finish_change(result, cx);
            }
            Some(event) if event.is_recurring() => {
                self.prompt = Some(Prompt::Scope(Pending::Update {
                    event_id: event.id,
                    draft,
                }));
                cx.notify();
            }
            Some(event) => {
                let pending = Pending::Update {
                    event_id: event.id,
                    draft,
                };
                self.commit(pending, ChangeScope::None, cx);
            }
        }
    }

    /// Delete in the details: the scope for a recurring event, then the confirmation (FR-016,
    /// FR-017).
    fn delete_event(&mut self, event_id: i64, cx: &mut Context<Self>) {
        let recurring = self
            .store
            .event(event_id)
            .ok()
            .flatten()
            .is_some_and(|e| e.is_recurring());
        self.prompt = Some(if recurring {
            Prompt::Scope(Pending::Delete { event_id })
        } else {
            Prompt::ConfirmDelete {
                event_id,
                scope: ChangeScope::None,
            }
        });
        cx.notify();
    }

    /// The user picked a scope: deletes ask for confirmation, edits warn when later changed
    /// occurrences would be lost (FR-037).
    pub(super) fn choose_scope(&mut self, scope: ChangeScope, cx: &mut Context<Self>) {
        let Some(Prompt::Scope(pending)) = self.prompt.take() else {
            return;
        };
        match pending {
            Pending::Delete { event_id } => {
                self.prompt = Some(Prompt::ConfirmDelete { event_id, scope });
            }
            Pending::Update { event_id, draft } => {
                let warn = self
                    .store
                    .needs_series_confirmation(event_id, scope)
                    .unwrap_or(false);
                let pending = Pending::Update { event_id, draft };
                if warn {
                    self.prompt = Some(Prompt::SeriesWarning { pending, scope });
                } else {
                    self.commit(pending, scope, cx);
                }
            }
        }
        cx.notify();
    }

    /// Queues the change and asks the daemon to send it.
    pub(super) fn commit(&mut self, pending: Pending, scope: ChangeScope, cx: &mut Context<Self>) {
        let result = match pending {
            Pending::Update { event_id, draft } => {
                self.store.queue_update(event_id, scope, &draft).map(|_| ())
            }
            Pending::Delete { event_id } => self.store.queue_delete(event_id, scope).map(|_| ()),
        };
        self.finish_change(result, cx);
    }

    fn finish_change(&mut self, result: astro_core::store::Result<()>, cx: &mut Context<Self>) {
        self.prompt = None;
        match result {
            Ok(()) => {
                // The daemon may not run; the change stays queued and goes out later (FR-031).
                self.link.send(&Command::ChangesQueued).ok();
                self.panel = None;
                self.reload();
            }
            Err(e) => {
                let message =
                    rust_i18n::t!("event.save_failed", detail = e.to_string()).into_owned();
                match &mut self.panel {
                    Some(EventPanel::Editor(editor)) => editor.error = Some(message),
                    _ => eprintln!("astro-calendar: {message}"),
                }
            }
        }
        cx.notify();
    }

    /// When an event happens, in the user's words.
    pub(super) fn event_when(&self, event: &Event) -> String {
        let tz = self.clock.tz();
        match (event.start, event.end) {
            (EventTime::At(start), EventTime::At(end)) => {
                let (start, end) = (tz.to_datetime(start), tz.to_datetime(end));
                let day = |d: DateTime| {
                    format!(
                        "{}, {}",
                        i18n::weekday_name(self.language, d.date().weekday(), true),
                        i18n::day_and_month(self.language, d.date())
                    )
                };
                let time = |d: DateTime| i18n::format_time(d.time(), self.time_format);
                if start.date() == end.date() {
                    format!("{} {} – {}", day(start), time(start), time(end))
                } else {
                    format!(
                        "{} {} – {} {}",
                        day(start),
                        time(start),
                        day(end),
                        time(end)
                    )
                }
            }
            (EventTime::Date(start), EventTime::Date(end)) => {
                let last = end.yesterday().unwrap_or(end).max(start);
                let day = |d: jiff::civil::Date| i18n::day_and_month(self.language, d);
                if last == start {
                    format!("{} · {}", day(start), i18n::text("event.all_day"))
                } else {
                    format!(
                        "{} – {} · {}",
                        day(start),
                        day(last),
                        i18n::text("event.all_day")
                    )
                }
            }
            _ => String::new(),
        }
    }

    pub(super) fn render_event_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = match self.panel.as_ref()? {
            EventPanel::Details(id) => self.render_details(*id, window, cx),
            EventPanel::Editor(_) => self.render_editor(cx),
            EventPanel::Conflict(id) => self.render_conflict(*id, window, cx),
        };
        let prompt = self.render_prompt(cx);
        Some(
            v_flex()
                .size_full()
                .p_4()
                .gap_3()
                .children(prompt)
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_details(
        &mut self,
        event_id: i64,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Ok(Some(event)) = self.store.event(event_id) else {
            self.panel = None;
            return div().into_any_element();
        };
        let calendar = self.calendars.iter().find(|c| c.id == event.calendar_id);
        let writable = calendar.is_some_and(|c| c.writable) && event.kind != EventKind::Master;
        let attendees = self.store.attendees(event_id).unwrap_or_default();
        let theme = cx.theme();
        let line = |text: String| div().text_sm().child(text);
        v_flex()
            .id("event-details")
            .test_support()
            .gap_2()
            .child(div().text_xl().child(Self::event_title(&event)))
            .child(line(self.event_when(&event)))
            .when(!event.location.is_empty(), |d| {
                d.child(line(event.location.clone()))
            })
            .children(calendar.map(|c| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(c.name.clone())
            }))
            .when(!event.description.is_empty(), |d| {
                d.child(div().text_sm().child(event.description.clone()))
            })
            .child(self.render_people(&event, &attendees, cx))
            .when(!writable, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(i18n::text("event.read_only")),
                )
            })
            .children(self.render_response_buttons(&event, cx))
            .child(
                h_flex()
                    .gap_2()
                    .when(writable, |d| {
                        d.child(
                            Button::new("event-edit")
                                .label(i18n::text("event.edit"))
                                .small()
                                .primary()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_event(event_id, window, cx)
                                })),
                        )
                        .child(
                            Button::new("event-delete")
                                .label(i18n::text("event.delete"))
                                .small()
                                .danger()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_event(event_id, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("event-close")
                            .label(i18n::text("event.close"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(EventPanel::Editor(editor)) = &self.panel else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let label = |key: &str| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(i18n::text(key))
        };
        let is_new = editor.event.is_none();
        let calendars = self
            .calendars
            .iter()
            .filter(|c| c.writable)
            .map(|c| {
                let id = c.id;
                Button::new(format!("event-calendar-{id}"))
                    .label(c.name.clone())
                    .small()
                    .outline()
                    .selected(editor.calendar_id == Some(id))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(EventPanel::Editor(editor)) = &mut this.panel {
                            editor.calendar_id = Some(id);
                            editor.error = None;
                        }
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let repeats = REPEATS.map(|(repeat, id, key)| {
            Button::new(id)
                .label(i18n::text(key))
                .small()
                .outline()
                .selected(editor.repeat == repeat)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(EventPanel::Editor(editor)) = &mut this.panel {
                        editor.repeat = repeat;
                    }
                    cx.notify();
                }))
        });
        let all_day = editor.all_day;
        v_flex()
            .id("event-editor")
            .test_support()
            .gap_2()
            .max_w(gpui_kit::px(640.))
            .child(label("event.title"))
            .child(Input::new(&editor.title).id("event-title"))
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        v_flex().gap_1().child(label("event.start")).child(
                            div()
                                .id("event-start")
                                .test_support()
                                .child(DatePicker::new(&editor.start)),
                        ),
                    )
                    .child(
                        v_flex().gap_1().child(label("event.end")).child(
                            div()
                                .id("event-end")
                                .test_support()
                                .child(DatePicker::new(&editor.end)),
                        ),
                    ),
            )
            .child(
                Checkbox::new("event-all-day")
                    .label(i18n::text("event.all_day"))
                    .checked(all_day)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_all_day(*checked, window, cx)
                    })),
            )
            .when(is_new, |d| {
                d.child(label("event.repeat"))
                    .child(h_flex().gap_2().flex_wrap().children(repeats))
                    .child(label("event.calendar"))
                    .child(h_flex().gap_2().flex_wrap().children(calendars))
            })
            .child(label("event.location"))
            .child(Input::new(&editor.location).id("event-location"))
            .child(label("event.description"))
            .child(
                div()
                    .id("event-description")
                    .test_support()
                    .child(Textarea::new(&editor.description).h(gpui_kit::px(96.))),
            )
            .child(label("event.attendees"))
            .child(Input::new(&editor.attendees).id("event-attendees"))
            .children(
                editor
                    .error
                    .clone()
                    .map(|e| div().text_sm().text_color(theme.danger).child(e)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("event-save")
                            .label(i18n::text("event.save"))
                            .small()
                            .primary()
                            .disabled(is_new && editor.calendar_id.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx))),
                    )
                    .child(
                        Button::new("event-cancel")
                            .label(i18n::text("common.cancel"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))),
                    ),
            )
            .into_any_element()
    }
}
