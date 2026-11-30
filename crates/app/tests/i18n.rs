//! T096: UI language and time format (FR-040, FR-041; data-model.md Setting).

use astro_calendar::i18n::{
    day_and_month, format_time, language, language_for_locale, month_name, text_in, time_format,
    untranslated_keys, weekday_name,
};
use astro_core::model::{Language, TimeFormat};
use jiff::civil::{Weekday, date, time};

#[test]
fn ukrainian_system_locales_give_ukrainian() {
    for locale in ["uk", "uk-UA", "uk_UA.UTF-8", "UK-ua"] {
        assert_eq!(language_for_locale(Some(locale)), Language::Uk, "{locale}");
    }
}

#[test]
fn other_system_locales_give_english() {
    for locale in [
        Some("en-US"),
        Some("de-DE"),
        Some("ru-UA"),
        Some("C"),
        Some(""),
        None,
    ] {
        assert_eq!(language_for_locale(locale), Language::En, "{locale:?}");
    }
}

#[test]
fn the_setting_overrides_the_system_language() {
    assert_eq!(language(Some(Language::En), Language::Uk), Language::En);
    assert_eq!(language(Some(Language::Uk), Language::En), Language::Uk);
    assert_eq!(language(None, Language::Uk), Language::Uk);
}

#[test]
fn time_format_follows_the_language_until_set() {
    assert_eq!(time_format(None, Language::Uk), TimeFormat::H24);
    assert_eq!(time_format(None, Language::En), TimeFormat::H12);
    assert_eq!(
        time_format(Some(TimeFormat::H24), Language::En),
        TimeFormat::H24
    );
    assert_eq!(
        time_format(Some(TimeFormat::H12), Language::Uk),
        TimeFormat::H12
    );
}

#[test]
fn times_are_formatted_in_12_and_24_hours() {
    assert_eq!(format_time(time(14, 30, 0, 0), TimeFormat::H24), "14:30");
    assert_eq!(format_time(time(9, 5, 0, 0), TimeFormat::H24), "09:05");
    assert_eq!(format_time(time(14, 30, 0, 0), TimeFormat::H12), "2:30 PM");
    assert_eq!(format_time(time(0, 5, 0, 0), TimeFormat::H12), "12:05 AM");
    assert_eq!(format_time(time(12, 0, 0, 0), TimeFormat::H12), "12:00 PM");
}

#[test]
fn every_text_has_english_and_ukrainian() {
    assert_eq!(untranslated_keys(), Vec::<String>::new());
}

#[test]
fn dates_read_naturally_in_each_language() {
    assert_eq!(month_name(Language::En, 12), "December");
    assert_eq!(month_name(Language::Uk, 12), "Грудень");
    assert_eq!(day_and_month(Language::En, date(2026, 12, 3)), "December 3");
    assert_eq!(day_and_month(Language::Uk, date(2026, 12, 3)), "3 грудня");
    assert_eq!(weekday_name(Language::En, Weekday::Thursday, true), "Thu");
    assert_eq!(
        weekday_name(Language::Uk, Weekday::Thursday, false),
        "Четвер"
    );
}

#[test]
fn texts_come_in_the_requested_language() {
    assert_eq!(text_in(Language::En, "toolbar.today"), "Today");
    assert_eq!(text_in(Language::Uk, "toolbar.today"), "Сьогодні");
}
