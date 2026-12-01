//! The endless agenda (FR-039): only days with events, loaded month by month while the user
//! scrolls in either direction.

use std::rc::Rc;

use astro_core::model::Event;
use astro_core::store::Store;
use gpui_kit::component::{ActiveTheme, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels, ScrollEvent,
    ScrollStrategy, Size, StatefulInteractiveElement, Styled, TestSupportExt, Window, div, point,
    px, size,
};
use jiff::ToSpan;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::CalendarApp;
use crate::i18n;
use crate::layout;

/// Height of a day's date line.
const DAY_HEADER: f32 = 32.;
/// Height of one event row.
const ROW: f32 = 28.;
/// Space below each day.
const DAY_GAP: f32 = 8.;
/// Distance from an end of the list at which the next month loads.
const EDGE: f32 = 300.;

pub(super) struct Agenda {
    /// Loaded days `[from, to)`, whole months.
    from: Date,
    to: Date,
    events: Vec<Event>,
    days: Vec<(Date, Vec<usize>)>,
    sizes: Rc<Vec<Size<Pixels>>>,
    scroll: VirtualListScrollHandle,
    /// Scroll to the first day on or after this date after the next reload.
    scroll_to: Option<Date>,
}

fn add_months(day: Date, months: i64) -> Date {
    day.checked_add(months.months()).unwrap_or(day)
}

impl Agenda {
    pub(super) fn new(anchor: Date) -> Agenda {
        let mut agenda = Agenda {
            from: anchor,
            to: anchor,
            events: Vec::new(),
            days: Vec::new(),
            sizes: Rc::new(Vec::new()),
            scroll: VirtualListScrollHandle::new(),
            scroll_to: None,
        };
        agenda.reset(anchor);
        agenda
    }

    /// Loads one month before the anchor's month to two months after it, and scrolls to the
    /// anchor.
    pub(super) fn reset(&mut self, anchor: Date) {
        let month = anchor.first_of_month();
        self.from = add_months(month, -1);
        self.to = add_months(month, 2);
        self.scroll_to = Some(anchor);
    }

    pub(super) fn loaded(&self) -> (Date, Date) {
        (self.from, self.to)
    }

    /// The loaded months, for `FetchRange` outside the local copy.
    pub(super) fn months(&self) -> Vec<(Date, Date)> {
        let mut months = Vec::new();
        let mut start = self.from;
        while start < self.to {
            let end = add_months(start, 1);
            months.push((start, end));
            if end <= start {
                break;
            }
            start = end;
        }
        months
    }

    pub(super) fn reload(&mut self, store: &Store, tz: &TimeZone) {
        match store.events_in_period(self.from, self.to, tz) {
            Ok(events) => self.events = events,
            Err(e) => eprintln!("astro-calendar: cannot read events: {e}"),
        }
        self.days = layout::agenda_days(&self.events, self.from, self.to, tz);
        self.sizes = Rc::new(
            self.days
                .iter()
                .map(|(_, events)| size(px(1.), px(day_height(events.len()))))
                .collect(),
        );
        if let Some(target) = self.scroll_to.take() {
            let index = self
                .days
                .iter()
                .position(|(day, _)| *day >= target)
                .unwrap_or(self.days.len().saturating_sub(1));
            self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
    }

    fn content_height(&self) -> f32 {
        self.sizes.iter().map(|s| f32::from(s.height)).sum()
    }
}

fn day_height(events: usize) -> f32 {
    DAY_HEADER + events as f32 * ROW + DAY_GAP
}

impl CalendarApp {
    pub(super) fn render_agenda(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let content = if self.agenda.days.is_empty() {
            div()
                .p_4()
                .text_color(theme.muted_foreground)
                .child(i18n::text("agenda.empty"))
                .into_any_element()
        } else {
            v_virtual_list(
                cx.entity(),
                "agenda-list",
                self.agenda.sizes.clone(),
                |this, range, _, cx| range.map(|index| this.agenda_day(index, cx)).collect(),
            )
            .track_scroll(&self.agenda.scroll)
            .into_any_element()
        };
        div()
            .id("agenda")
            .size_full()
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| this.load_agenda_edges(cx)))
            .child(content)
            .into_any_element()
    }

    /// Loads the next or previous month when the list is scrolled near an end (FR-039).
    fn load_agenda_edges(&mut self, cx: &mut Context<Self>) {
        let offset = -f32::from(self.agenda.scroll.offset().y);
        let viewport = f32::from(self.agenda.scroll.bounds().size.height);
        let content = self.agenda.content_height();
        let near_bottom = content - offset - viewport < EDGE;
        let near_top = offset < EDGE;
        if !near_bottom && !near_top {
            return;
        }
        let tz = self.clock.tz().clone();
        if near_bottom {
            self.agenda.to = add_months(self.agenda.to, 1);
        }
        if near_top {
            self.agenda.from = add_months(self.agenda.from, -1);
        }
        let before = self.agenda.content_height();
        let first_day = self.agenda.days.first().map(|(day, _)| *day);
        self.agenda.reload(&self.store, &tz);
        if near_top {
            // Keep the same days on screen: move down by the height added above them.
            let added: f32 = self
                .agenda
                .days
                .iter()
                .zip(self.agenda.sizes.iter())
                .take_while(|((day, _), _)| Some(*day) < first_day)
                .map(|(_, s)| f32::from(s.height))
                .sum();
            if before > 0. {
                let x = self.agenda.scroll.offset().x;
                self.agenda
                    .scroll
                    .set_offset(point(x, px(-(offset + added))));
            }
        }
        for (start, end) in self.agenda.months() {
            self.ensure_range(start, end);
        }
        cx.notify();
    }

    fn agenda_day(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some((day, events)) = self.agenda.days.get(index) else {
            return div().into_any_element();
        };
        let day = *day;
        let is_today = day == self.clock.today();
        let header = format!(
            "{}, {}",
            i18n::weekday_name(self.language, day.weekday(), true),
            i18n::day_and_month(self.language, day)
        );
        let rows = events.iter().map(|&i| {
            let event = &self.agenda.events[i];
            let title = Self::event_title(event);
            h_flex()
                .id(format!("event-{}-{day}", event.id))
                .cursor_pointer()
                .on_click(cx.listener({
                    let id = event.id;
                    move |this, _, window, cx| this.open_event(id, window, cx)
                }))
                .h(px(ROW))
                .gap_2()
                .items_center()
                .aria_label(title.clone())
                .test_support()
                .child(
                    div()
                        .size(px(10.))
                        .flex_none()
                        .rounded_full()
                        .bg(self.calendar_color(event.calendar_id)),
                )
                .child(
                    div()
                        .w(px(140.))
                        .flex_none()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(self.agenda_time(event, day)),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .children(Self::sync_mark(event, &format!("event-{}-{day}", event.id)))
                        .child(div().truncate().child(title)),
                )
        });
        v_flex()
            .h(px(day_height(events.len())))
            .px_4()
            .child(
                div()
                    .h(px(DAY_HEADER))
                    .pt_2()
                    .text_sm()
                    .when(is_today, |d| d.text_color(theme.primary))
                    .child(header),
            )
            .children(rows)
            .into_any_element()
    }

    /// "09:00 – 09:30" for a timed event within one day, "All day" otherwise.
    fn agenda_time(&self, event: &Event, day: Date) -> String {
        use astro_core::model::EventTime;
        if let (EventTime::At(start), EventTime::At(end)) = (event.start, event.end) {
            let tz = self.clock.tz();
            let (start, end) = (tz.to_datetime(start), tz.to_datetime(end));
            let next_midnight = day
                .tomorrow()
                .ok()
                .map(|d| d.to_datetime(jiff::civil::Time::midnight()));
            if start.date() == day && Some(end) <= next_midnight {
                return format!(
                    "{} – {}",
                    i18n::format_time(start.time(), self.time_format),
                    i18n::format_time(end.time(), self.time_format)
                );
            }
        }
        i18n::text("grid.all_day")
    }
}
