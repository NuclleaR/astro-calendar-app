//! T094: UI settings (data-model.md Setting.language, time_format, week_start, last_view).

mod common;

use astro_core::model::{Language, TimeFormat, ViewKind};
use astro_core::store::Store;
use common::open_temp;
use jiff::civil::Weekday;

#[test]
fn defaults_on_a_fresh_store() {
    let (store, _) = open_temp();
    assert_eq!(
        store.language().unwrap(),
        None,
        "absent means from the system"
    );
    assert_eq!(
        store.time_format().unwrap(),
        None,
        "absent means by language"
    );
    assert_eq!(store.week_start().unwrap(), Weekday::Monday);
    assert_eq!(store.last_view().unwrap(), None);
}

#[test]
fn values_persist_across_reopen() {
    let (store, path) = open_temp();
    store.set_language(Some(Language::Uk)).unwrap();
    store.set_time_format(Some(TimeFormat::H12)).unwrap();
    store.set_week_start(Weekday::Sunday).unwrap();
    store.set_last_view(ViewKind::Agenda).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.language().unwrap(), Some(Language::Uk));
    assert_eq!(store.time_format().unwrap(), Some(TimeFormat::H12));
    assert_eq!(store.week_start().unwrap(), Weekday::Sunday);
    assert_eq!(store.last_view().unwrap(), Some(ViewKind::Agenda));
}

#[test]
fn clearing_language_and_time_format_restores_the_defaults() {
    let (store, _) = open_temp();
    store.set_language(Some(Language::En)).unwrap();
    store.set_time_format(Some(TimeFormat::H24)).unwrap();
    store.set_language(None).unwrap();
    store.set_time_format(None).unwrap();
    assert_eq!(store.language().unwrap(), None);
    assert_eq!(store.time_format().unwrap(), None);
}

#[test]
fn every_weekday_round_trips() {
    let (store, _) = open_temp();
    for day in [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ] {
        store.set_week_start(day).unwrap();
        assert_eq!(store.week_start().unwrap(), day);
    }
}

#[test]
fn unknown_stored_values_are_rejected_as_defaults() {
    let (store, _) = open_temp();
    for (key, value) in [
        ("language", "fr"),
        ("time_format", "h36"),
        ("week_start", "someday"),
        ("last_view", "year"),
    ] {
        store
            .conn()
            .execute(
                "INSERT INTO setting (key, value) VALUES (?1, ?2)",
                [key, value],
            )
            .unwrap();
    }
    assert_eq!(store.language().unwrap(), None);
    assert_eq!(store.time_format().unwrap(), None);
    assert_eq!(store.week_start().unwrap(), Weekday::Monday);
    assert_eq!(store.last_view().unwrap(), None);
}

#[test]
fn string_forms_match_the_data_model() {
    assert_eq!(Language::En.as_str(), "en");
    assert_eq!(Language::Uk.as_str(), "uk");
    assert_eq!(TimeFormat::H12.as_str(), "h12");
    assert_eq!(TimeFormat::H24.as_str(), "h24");
    for (view, text) in [
        (ViewKind::Day, "day"),
        (ViewKind::Week, "week"),
        (ViewKind::Month, "month"),
        (ViewKind::Agenda, "agenda"),
    ] {
        assert_eq!(view.as_str(), text);
        assert_eq!(text.parse::<ViewKind>().unwrap(), view);
    }
}
