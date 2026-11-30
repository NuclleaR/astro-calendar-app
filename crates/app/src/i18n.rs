//! UI language and time format (FR-040, FR-041; data-model.md Setting).
//!
//! Texts live in `locales/app.yml`. The same file holds Ukrainian texts for gpui-component,
//! which ships without them.

use std::collections::BTreeSet;
use std::sync::Once;

use astro_core::model::{Language, TimeFormat};
use gpui_kit::component as gpui_component;
use jiff::civil::{Date, Time, Weekday};

/// The namespace of gpui-component texts in `locales/app.yml`.
const COMPONENT_NAMESPACE: &str = "gpui_component.";

/// Ukrainian for a `uk` system locale (`uk`, `uk-UA`, `uk_UA.UTF-8`); English otherwise (FR-040).
pub fn language_for_locale(locale: Option<&str>) -> Language {
    Language::from_locale(locale)
}

/// The language of the operating system.
pub fn system_language() -> Language {
    language_for_locale(sys_locale::get_locale().as_deref())
}

/// The language to use: the setting, or the system language when unset (FR-040).
pub fn language(setting: Option<Language>, system: Language) -> Language {
    setting.unwrap_or(system)
}

/// The time format to use: the setting, or the language default when unset (FR-041).
pub fn time_format(setting: Option<TimeFormat>, language: Language) -> TimeFormat {
    setting.unwrap_or(match language {
        Language::Uk => TimeFormat::H24,
        Language::En => TimeFormat::H12,
    })
}

/// `14:30` or `2:30 PM`.
pub fn format_time(time: Time, format: TimeFormat) -> String {
    let (hour, minute) = (time.hour(), time.minute());
    match format {
        TimeFormat::H24 => format!("{hour:02}:{minute:02}"),
        TimeFormat::H12 => {
            let suffix = if hour < 12 { "AM" } else { "PM" };
            let hour = match hour % 12 {
                0 => 12,
                h => h,
            };
            format!("{hour}:{minute:02} {suffix}")
        }
    }
}

/// Switches every text, gpui-component's included, to `language`.
pub fn apply(language: Language) {
    static EXTEND: Once = Once::new();
    EXTEND.call_once(|| rust_i18n::extend!(gpui_component));
    rust_i18n::set_locale(language.as_str());
}

/// The text for `key` in the current language.
pub fn text(key: &str) -> String {
    rust_i18n::t!(key).into_owned()
}

/// The text for `key` in `language`.
pub fn text_in(language: Language, key: &str) -> String {
    rust_i18n::t!(key, locale = language.as_str()).into_owned()
}

/// The standalone month name, `month` in 1..=12: "December", "Грудень".
pub fn month_name(language: Language, month: i8) -> String {
    text_in(language, &format!("month.{month}"))
}

/// "December 3" or "3 грудня".
pub fn day_and_month(language: Language, date: Date) -> String {
    let month = text_in(language, &format!("month.of.{}", date.month()));
    match language {
        Language::En => format!("{month} {}", date.day()),
        Language::Uk => format!("{} {month}", date.day()),
    }
}

/// "Thursday" / "Thu", "Четвер" / "Чт".
pub fn weekday_name(language: Language, day: Weekday, short: bool) -> String {
    let name = match day {
        Weekday::Monday => "monday",
        Weekday::Tuesday => "tuesday",
        Weekday::Wednesday => "wednesday",
        Weekday::Thursday => "thursday",
        Weekday::Friday => "friday",
        Weekday::Saturday => "saturday",
        Weekday::Sunday => "sunday",
    };
    let key = if short {
        format!("weekday.short.{name}")
    } else {
        format!("weekday.{name}")
    };
    text_in(language, &key)
}

/// App keys that lack an English or a Ukrainian text.
pub fn untranslated_keys() -> Vec<String> {
    let backend = crate::_rust_i18n_backend();
    let keys = |locale: &str| -> BTreeSet<String> {
        backend
            .messages_for_locale(locale)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, _)| key.into_owned())
            .filter(|key| !key.starts_with(COMPONENT_NAMESPACE))
            .collect()
    };
    keys("en")
        .symmetric_difference(&keys("uk"))
        .cloned()
        .collect()
}
