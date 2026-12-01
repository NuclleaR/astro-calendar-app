//! Settings (FR-023, FR-040, FR-041): language, 12/24-hour time, the first day of the week
//! and the sync interval.

use astro_core::ipc::Command;
use astro_core::model::{Language, TimeFormat};
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::{Context, IntoElement, ParentElement, Styled, div};
use jiff::civil::Weekday;

use super::CalendarApp;
use crate::i18n;

/// The sync intervals offered, in minutes (FR-023; 15 is the default).
const INTERVALS: [u32; 4] = [5, 15, 30, 60];

const WEEKDAYS: [(Weekday, &str); 7] = [
    (Weekday::Monday, "monday"),
    (Weekday::Tuesday, "tuesday"),
    (Weekday::Wednesday, "wednesday"),
    (Weekday::Thursday, "thursday"),
    (Weekday::Friday, "friday"),
    (Weekday::Saturday, "saturday"),
    (Weekday::Sunday, "sunday"),
];

impl CalendarApp {
    fn set_language(&mut self, language: Option<Language>, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_language(language) {
            eprintln!("astro-calendar: cannot save the language: {e}");
        }
        self.language = i18n::language(language, i18n::system_language());
        i18n::apply(self.language);
        self.time_format =
            i18n::time_format(self.store.time_format().ok().flatten(), self.language);
        cx.notify();
    }

    fn set_time_format(&mut self, format: Option<TimeFormat>, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_time_format(format) {
            eprintln!("astro-calendar: cannot save the time format: {e}");
        }
        self.time_format = i18n::time_format(format, self.language);
        cx.notify();
    }

    fn set_week_start(&mut self, day: Weekday, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_week_start(day) {
            eprintln!("astro-calendar: cannot save the first day of the week: {e}");
        }
        self.week_start = day;
        self.reload();
        cx.notify();
    }

    /// FR-023: the sync interval; the daemon applies it from the next sync on.
    fn set_sync_interval(&mut self, minutes: u32, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_sync_interval_minutes(minutes) {
            eprintln!("astro-calendar: cannot save the sync interval: {e}");
        }
        self.link.send(&Command::SettingsChanged).ok();
        cx.notify();
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let stored_language = self.store.language().ok().flatten();
        let stored_format = self.store.time_format().ok().flatten();

        let languages = [
            (
                None,
                "settings-language-system",
                i18n::text("settings.language.system"),
            ),
            (
                Some(Language::En),
                "settings-language-en",
                "English".to_owned(),
            ),
            (
                Some(Language::Uk),
                "settings-language-uk",
                "Українська".to_owned(),
            ),
        ]
        .map(|(value, id, label)| {
            Button::new(id)
                .label(label)
                .small()
                .outline()
                .selected(stored_language == value)
                .on_click(cx.listener(move |this, _, _, cx| this.set_language(value, cx)))
        });

        let formats = [
            (
                None,
                "settings-time-default",
                "settings.time_format.default",
            ),
            (
                Some(TimeFormat::H12),
                "settings-time-h12",
                "settings.time_format.h12",
            ),
            (
                Some(TimeFormat::H24),
                "settings-time-h24",
                "settings.time_format.h24",
            ),
        ]
        .map(|(value, id, key)| {
            Button::new(id)
                .label(i18n::text(key))
                .small()
                .outline()
                .selected(stored_format == value)
                .on_click(cx.listener(move |this, _, _, cx| this.set_time_format(value, cx)))
        });

        let weekdays = WEEKDAYS.map(|(day, name)| {
            Button::new(format!("settings-week-start-{name}"))
                .label(i18n::weekday_name(self.language, day, false))
                .small()
                .outline()
                .selected(self.week_start == day)
                .on_click(cx.listener(move |this, _, _, cx| this.set_week_start(day, cx)))
        });

        let interval = self.store.sync_interval_minutes().unwrap_or(15);
        let intervals = INTERVALS.map(|minutes| {
            Button::new(format!("settings-interval-{minutes}"))
                .label(rust_i18n::t!("settings.minutes", count = minutes).into_owned())
                .small()
                .outline()
                .selected(interval == minutes)
                .on_click(cx.listener(move |this, _, _, cx| this.set_sync_interval(minutes, cx)))
        });

        let section = |title: String| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(title)
        };
        v_flex()
            .p_4()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(section(i18n::text("settings.language")))
                    .child(h_flex().gap_2().flex_wrap().children(languages)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section(i18n::text("settings.time_format")))
                    .child(h_flex().gap_2().flex_wrap().children(formats)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section(i18n::text("settings.week_start")))
                    .child(h_flex().gap_2().flex_wrap().children(weekdays)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(section(i18n::text("settings.sync_interval")))
                    .child(h_flex().gap_2().flex_wrap().children(intervals)),
            )
    }
}
