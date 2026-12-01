//! The month grid (FR-010, FR-013): whole weeks, multi-day events span cells, overflow shows
//! "+N more" and opens the day.

use astro_core::model::EventTime;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, px, relative,
};
use jiff::ToSpan;

use super::CalendarApp;
use crate::i18n;
use crate::layout::{self, Bar};

/// Height of the date line at the top of a cell.
const DATE_ROW: f32 = 24.;
/// Height of one lane of bars.
const LANE: f32 = 20.;
/// Toolbar plus weekday header, subtracted from the window height to size the rows.
const CHROME: f32 = 48. + 28.;

impl CalendarApp {
    pub(super) fn render_month(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let period = self.period();
        let weeks = layout::month_weeks(&self.events, period, self.clock.tz());
        let rows = weeks.len().max(1) as f32;
        let row_height = (f32::from(window.viewport_size().height) - CHROME) / rows;
        let lanes_fit = (((row_height - DATE_ROW) / LANE).floor() as usize).max(1);
        let today = self.clock.today();
        let theme = cx.theme();

        let header = h_flex()
            .flex_none()
            .h(px(28.))
            .border_b_1()
            .border_color(theme.border)
            .children(period.days().take(7).map(|day| {
                div()
                    .flex_1()
                    .px_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(i18n::weekday_name(self.language, day.weekday(), true))
            }));

        let rows_el = weeks.iter().enumerate().map(|(week, bars)| {
            let week_days: Vec<_> = period.days().skip(week * 7).take(7).collect();
            let used = bars.iter().map(|b| b.lane + 1).max().unwrap_or(0);
            let shown_lanes = if used > lanes_fit {
                lanes_fit.saturating_sub(1)
            } else {
                lanes_fit
            };
            let cells = week_days.iter().enumerate().map(|(cell, day)| {
                let day = *day;
                let hidden = bars
                    .iter()
                    .filter(|b| b.lane >= shown_lanes && b.first <= cell && cell < b.first + b.span)
                    .count();
                let in_month = day.month() == self.anchor.month();
                div()
                    .id(format!("month-cell-{day}"))
                    .relative()
                    .flex_1()
                    .h_full()
                    .border_l_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id(format!("month-day-{day}"))
                            .px_2()
                            .h(px(DATE_ROW))
                            .text_sm()
                            .cursor_pointer()
                            .when(!in_month, |d| d.text_color(theme.muted_foreground))
                            .when(day == today, |d| d.text_color(theme.primary))
                            .child(day.day().to_string())
                            .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx))),
                    )
                    .when(hidden > 0, |d| {
                        d.child(
                            div()
                                .id(format!("month-more-{day}"))
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(DATE_ROW + shown_lanes as f32 * LANE))
                                .px_2()
                                .text_xs()
                                .cursor_pointer()
                                .text_color(theme.muted_foreground)
                                .child(rust_i18n::t!("month.more", count = hidden).into_owned())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.open_day(day, cx)),
                                ),
                        )
                    })
            });
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .border_b_1()
                .border_color(theme.border)
                .child(h_flex().size_full().children(cells))
                .children(
                    bars.iter()
                        .filter(|b| b.lane < shown_lanes)
                        .map(|bar| self.month_bar(bar, week, cx)),
                )
        });

        v_flex()
            .id("month-grid")
            .size_full()
            .child(header)
            .child(v_flex().flex_1().min_h_0().children(rows_el))
            .into_any_element()
    }

    fn month_bar(&self, bar: &Bar, week: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let event = &self.events[bar.event];
        let title = Self::event_title(event);
        let color = self.calendar_color(event.calendar_id);
        let base = div()
            .id(format!("event-{}-week-{week}", event.id))
            .cursor_pointer()
            .on_click(cx.listener({
                let id = event.id;
                move |this, _, window, cx| this.open_event(id, window, cx)
            }))
            .absolute()
            .top(px(DATE_ROW + bar.lane as f32 * LANE))
            .left(relative(bar.first as f32 / 7.))
            .w(relative(bar.span as f32 / 7.))
            .h(px(LANE - 2.))
            .px_1()
            .overflow_hidden()
            .text_xs()
            .aria_label(title.clone())
            .test_support();
        // A timed event within one day reads as "09:00 Title" with a dot; others are bars.
        let single_day_start = match (event.start, event.end) {
            (EventTime::At(start), EventTime::At(end)) => {
                let tz = self.clock.tz();
                let (start, end) = (tz.to_datetime(start), tz.to_datetime(end));
                let last = end.checked_sub(1.nanosecond()).unwrap_or(end).date();
                (start.date() == last.max(start.date())).then_some(start)
            }
            _ => None,
        };
        if let Some(start) = single_day_start {
            let label = format!(
                "{} {title}",
                i18n::format_time(start.time(), self.time_format)
            );
            base.child(
                h_flex()
                    .gap_1()
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                    .child(
                        h_flex()
                            .gap_1()
                            .children(Self::sync_mark(
                                event,
                                &format!("event-{}-week-{week}", event.id),
                            ))
                            .child(div().truncate().child(label)),
                    ),
            )
        } else {
            base.rounded_sm()
                .bg(color)
                .text_color(gpui_kit::white())
                .child(
                    h_flex()
                        .gap_1()
                        .children(Self::sync_mark(
                            event,
                            &format!("event-{}-week-{week}", event.id),
                        ))
                        .child(div().truncate().child(title)),
                )
        }
    }
}
