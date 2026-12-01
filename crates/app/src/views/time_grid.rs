//! The week and day time grid (research R1; FR-010, FR-013).

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, point, px, relative,
};
use jiff::civil::time;

use super::CalendarApp;
use crate::i18n;
use crate::layout::{self, Bar, TimedBlock};

/// Height of one hour in the grid.
const HOUR_HEIGHT: f32 = 48.;
/// The shortest block drawn, in minutes (16 px); shorter events overlap by this height.
const MIN_BLOCK_MINUTES: u32 = 20;
/// Width of the hour labels on the left.
const GUTTER: f32 = 64.;
/// Height of one lane in the all-day row.
const LANE: f32 = 22.;

#[derive(Default)]
pub(super) struct GridState {
    scroll: ScrollHandle,
    /// The grid opens scrolled to the current hour once.
    scrolled: bool,
}

impl CalendarApp {
    pub(super) fn render_time_grid(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let period = self.period();
        let grid = layout::time_grid(&self.events, period, self.clock.tz(), MIN_BLOCK_MINUTES);
        let days: Vec<_> = period.days().collect();
        let columns = days.len().max(1) as f32;
        let now = self.clock.now();
        let today = now.date();

        if !self.grid.scrolled {
            self.grid.scrolled = true;
            let hour = f32::from(now.hour().max(1) - 1);
            self.grid
                .scroll
                .set_offset(point(px(0.), px(-hour * HOUR_HEIGHT)));
        }

        let theme = cx.theme();
        let header = h_flex()
            .flex_none()
            .border_b_1()
            .border_color(theme.border)
            .child(div().w(px(GUTTER)).flex_none())
            .children(days.iter().map(|day| {
                let is_today = *day == today;
                v_flex()
                    .flex_1()
                    .items_center()
                    .py_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(i18n::weekday_name(self.language, day.weekday(), true)),
                    )
                    .child(
                        div()
                            .text_lg()
                            .when(is_today, |d| d.text_color(theme.primary))
                            .child(day.day().to_string()),
                    )
            }));

        let lanes = grid.all_day.iter().map(|b| b.lane + 1).max().unwrap_or(0);
        let all_day = h_flex()
            .flex_none()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .w(px(GUTTER))
                    .flex_none()
                    .px_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(i18n::text("grid.all_day")),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h(px(lanes as f32 * LANE + 4.))
                    .children(
                        grid.all_day
                            .iter()
                            .map(|bar| self.all_day_bar(bar, columns, cx)),
                    ),
            );

        let hour_labels = v_flex()
            .w(px(GUTTER))
            .flex_none()
            .children((0..24).map(|hour| {
                div()
                    .h(px(HOUR_HEIGHT))
                    .px_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when(hour > 0, |d| {
                        d.child(i18n::format_time(time(hour, 0, 0, 0), self.time_format))
                    })
            }));

        let day_columns = days.iter().enumerate().map(|(index, day)| {
            let blocks: Vec<&TimedBlock> = grid.blocks.iter().filter(|b| b.day == index).collect();
            let now_line = (*day == today).then(|| {
                let minutes = f32::from(now.hour()) * 60. + f32::from(now.minute());
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(minutes * HOUR_HEIGHT / 60.))
                    .h(px(2.))
                    .bg(theme.danger)
            });
            div()
                .relative()
                .flex_1()
                .h_full()
                .border_l_1()
                .border_color(theme.border)
                .children((0..24).map(|hour| {
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(hour as f32 * HOUR_HEIGHT))
                        .h(px(HOUR_HEIGHT))
                        .border_t_1()
                        .border_color(theme.border.opacity(0.5))
                }))
                .children(blocks.into_iter().map(|block| self.timed_block(block, cx)))
                .children(now_line)
        });

        let body = h_flex()
            .h(px(24. * HOUR_HEIGHT))
            .w_full()
            .child(hour_labels)
            .children(day_columns);

        v_flex()
            .id("time-grid")
            .size_full()
            .child(header)
            .child(all_day)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("time-grid-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.grid.scroll)
                            .child(body),
                    )
                    .vertical_scrollbar(&self.grid.scroll),
            )
            .into_any_element()
    }

    fn all_day_bar(&self, bar: &Bar, columns: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let event = &self.events[bar.event];
        let title = Self::event_title(event);
        div()
            .id(format!("event-{}-all-day", event.id))
            .cursor_pointer()
            .on_click(cx.listener({
                let id = event.id;
                move |this, _, window, cx| this.open_event(id, window, cx)
            }))
            .absolute()
            .top(px(bar.lane as f32 * LANE + 2.))
            .left(relative(bar.first as f32 / columns))
            .w(relative(bar.span as f32 / columns))
            .h(px(LANE - 2.))
            .px_1()
            .rounded_sm()
            .overflow_hidden()
            .bg(self.calendar_color(event.calendar_id))
            .text_color(gpui_kit::white())
            .text_xs()
            .aria_label(title.clone())
            .test_support()
            .child(
                h_flex()
                    .gap_1()
                    .children(Self::sync_mark(
                        event,
                        &format!("event-{}-all-day", event.id),
                    ))
                    .child(div().truncate().child(title)),
            )
    }

    fn timed_block(&self, block: &TimedBlock, cx: &Context<Self>) -> impl IntoElement + use<> {
        let event = &self.events[block.event];
        let title = Self::event_title(event);
        let duration = (block.end_minute.saturating_sub(block.start_minute)).max(MIN_BLOCK_MINUTES);
        let start = time(
            (block.start_minute / 60) as i8,
            (block.start_minute % 60) as i8,
            0,
            0,
        );
        let columns = block.columns as f32;
        div()
            .id(format!("event-{}-grid", event.id))
            .cursor_pointer()
            .on_click(cx.listener({
                let id = event.id;
                move |this, _, window, cx| this.open_event(id, window, cx)
            }))
            .absolute()
            .top(px(block.start_minute as f32 * HOUR_HEIGHT / 60.))
            .h(px(duration as f32 * HOUR_HEIGHT / 60. - 1.))
            .left(relative(block.column as f32 / columns))
            .w(relative(1. / columns))
            .px_1()
            .rounded_sm()
            .overflow_hidden()
            .border_1()
            .border_color(gpui_kit::white())
            .bg(self.calendar_color(event.calendar_id))
            .text_color(gpui_kit::white())
            .text_xs()
            .aria_label(title.clone())
            .test_support()
            .child(
                h_flex()
                    .gap_1()
                    .children(Self::sync_mark(event, &format!("event-{}-grid", event.id)))
                    .child(div().truncate().child(title)),
            )
            .child(
                div()
                    .opacity(0.85)
                    .child(i18n::format_time(start, self.time_format)),
            )
    }
}
