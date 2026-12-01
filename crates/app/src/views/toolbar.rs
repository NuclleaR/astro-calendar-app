//! The toolbar: today, previous/next, the period title, the view switch and settings (FR-010).

use astro_core::ipc::Command;
use astro_core::model::ViewKind;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, IconName, Selectable, Sizable, h_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, TestSupportExt,
    div, px,
};

use super::CalendarApp;
use crate::i18n;
use crate::layout;

const VIEWS: [(ViewKind, &str, &str); 4] = [
    (ViewKind::Day, "view-day", "view.day"),
    (ViewKind::Week, "view-week", "view.week"),
    (ViewKind::Month, "view-month", "view.month"),
    (ViewKind::Agenda, "view-agenda", "view.agenda"),
];

impl CalendarApp {
    /// FR-026: the Sync button.
    fn sync_now(&mut self, cx: &mut Context<Self>) {
        if self.link.send(&Command::SyncNow).is_err() {
            eprintln!("astro-calendar: the daemon is not running; it syncs when it starts");
        }
        cx.notify();
    }

    /// FR-027: "Syncing…" while any account syncs, else the time of the last success.
    fn render_sync_status(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let in_progress = self.sync_states.iter().any(|(_, s)| s.in_progress);
        let last = self
            .sync_states
            .iter()
            .filter_map(|(_, s)| s.last_success_at)
            .max();
        let status = if in_progress {
            div()
                .id("sync-in-progress")
                .test_support()
                .child(i18n::text("sync.in_progress"))
        } else if let Some(last) = last {
            let local = self.clock.tz().to_datetime(last);
            let time = i18n::format_time(local.time(), self.time_format);
            let text = if local.date() == self.clock.today() {
                time
            } else {
                format!(
                    "{}, {time}",
                    i18n::day_and_month(self.language, local.date())
                )
            };
            div()
                .id("sync-last-success")
                .test_support()
                .child(rust_i18n::t!("sync.last_success", time = text).into_owned())
        } else {
            return div().into_any_element();
        };
        status
            .text_xs()
            .text_color(theme.muted_foreground)
            .into_any_element()
    }

    /// "December 2026", "November – December 2026", or the full date in the day view.
    fn period_title(&self) -> String {
        let lang = self.language;
        match self.view {
            ViewKind::Day => format!(
                "{}, {} {}",
                i18n::weekday_name(lang, self.anchor.weekday(), false),
                i18n::day_and_month(lang, self.anchor),
                self.anchor.year()
            ),
            ViewKind::Week => {
                let period = layout::period(self.view, self.anchor, self.week_start);
                let last = period.end.yesterday().unwrap_or(period.start);
                if last.month() == period.start.month() {
                    format!("{} {}", i18n::month_name(lang, last.month()), last.year())
                } else {
                    format!(
                        "{} – {} {}",
                        i18n::month_name(lang, period.start.month()),
                        i18n::month_name(lang, last.month()),
                        last.year()
                    )
                }
            }
            ViewKind::Month | ViewKind::Agenda => format!(
                "{} {}",
                i18n::month_name(lang, self.anchor.month()),
                self.anchor.year()
            ),
        }
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let views = VIEWS.map(|(view, id, key)| {
            Button::new(id)
                .label(i18n::text(key))
                .small()
                .ghost()
                .selected(self.view == view && !self.settings_open)
                .on_click(cx.listener(move |this, _, _, cx| this.set_view(view, cx)))
        });
        h_flex()
            .h(px(48.))
            .flex_none()
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("nav-today")
                    .label(i18n::text("toolbar.today"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let today = this.clock.today();
                        this.move_to(today, cx);
                    })),
            )
            .child(
                Button::new("nav-previous")
                    .icon(IconName::ChevronLeft)
                    .small()
                    .ghost()
                    .tooltip(i18n::text("toolbar.previous"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let anchor = layout::step(this.view, this.anchor, false);
                        this.move_to(anchor, cx);
                    })),
            )
            .child(
                Button::new("nav-next")
                    .icon(IconName::ChevronRight)
                    .small()
                    .ghost()
                    .tooltip(i18n::text("toolbar.next"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let anchor = layout::step(this.view, this.anchor, true);
                        this.move_to(anchor, cx);
                    })),
            )
            .child(div().text_lg().child(self.period_title()))
            .child(
                Button::new("new-event")
                    .icon(IconName::Plus)
                    .label(i18n::text("event.new"))
                    .small()
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.new_event(window, cx))),
            )
            .child(div().flex_1())
            .child(self.render_sync_status(cx))
            .child(
                Button::new("sync-now")
                    .label(i18n::text("toolbar.sync"))
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.sync_now(cx))),
            )
            .child(h_flex().gap_1().children(views))
            .child(
                Button::new("open-settings")
                    .icon(IconName::Settings)
                    .small()
                    .ghost()
                    .selected(self.settings_open)
                    .tooltip(i18n::text("toolbar.settings"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_open = !this.settings_open;
                        this.panel = None;
                        this.prompt = None;
                        cx.notify();
                    })),
            )
    }
}
