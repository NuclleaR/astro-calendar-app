//! T012: domain types and validation rules (data-model.md).

use astro_core::model::{
    AccountKind, AccountStatus, ChangeOp, ChangeScope, ChangeState, EventKind, EventSyncState,
    EventTime, ModelError, Provider, Response, effective_color, validate_color, validate_email,
    validate_event_times, validate_time_zone,
};
use jiff::Timestamp;
use jiff::civil::date;

fn round_trip<T>(values: &[T])
where
    T: Copy + PartialEq + std::fmt::Debug + std::str::FromStr + AsRef<str>,
    <T as std::str::FromStr>::Err: std::fmt::Debug,
{
    for value in values {
        let text = value.as_ref();
        let parsed: T = text.parse().unwrap();
        assert_eq!(&parsed, value, "round-trip of {text}");
    }
}

#[test]
fn every_enum_round_trips_as_a_string() {
    round_trip(&[Provider::Microsoft, Provider::Google]);
    round_trip(&[AccountKind::Work, AccountKind::Personal]);
    round_trip(&[
        AccountStatus::Active,
        AccountStatus::ReauthRequired,
        AccountStatus::ConsentRequired,
    ]);
    round_trip(&[
        EventKind::Single,
        EventKind::Occurrence,
        EventKind::Exception,
        EventKind::Master,
    ]);
    round_trip(&[
        Response::None,
        Response::Accepted,
        Response::Declined,
        Response::Tentative,
        Response::NeedsAction,
        Response::Organizer,
    ]);
    round_trip(&[
        EventSyncState::Synced,
        EventSyncState::Pending,
        EventSyncState::Conflict,
    ]);
    round_trip(&[
        ChangeOp::Create,
        ChangeOp::Update,
        ChangeOp::Delete,
        ChangeOp::Respond,
    ]);
    round_trip(&[
        ChangeScope::None,
        ChangeScope::This,
        ChangeScope::Following,
        ChangeScope::Series,
    ]);
    round_trip(&[
        ChangeState::Queued,
        ChangeState::Sending,
        ChangeState::Conflict,
        ChangeState::Failed,
    ]);
    assert_eq!(Provider::Microsoft.as_ref(), "microsoft");
    assert_eq!(AccountStatus::ReauthRequired.as_ref(), "reauth_required");
    assert!("nonsense".parse::<Provider>().is_err());
}

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

#[test]
fn timed_events_need_end_not_before_start() {
    assert!(
        validate_event_times(
            false,
            &at("2026-12-01T09:00:00Z"),
            &at("2026-12-01T10:00:00Z")
        )
        .is_ok()
    );
    // Outlook and Google allow zero-length events (plan.md Deviations).
    assert!(
        validate_event_times(
            false,
            &at("2026-12-01T10:00:00Z"),
            &at("2026-12-01T10:00:00Z")
        )
        .is_ok()
    );
    assert_eq!(
        validate_event_times(
            false,
            &at("2026-12-01T10:00:00Z"),
            &at("2026-12-01T09:00:00Z")
        ),
        Err(ModelError::EndNotAfterStart)
    );
}

#[test]
fn all_day_events_use_whole_days_with_exclusive_end() {
    let d1 = EventTime::Date(date(2026, 12, 1));
    let d2 = EventTime::Date(date(2026, 12, 2));
    assert!(validate_event_times(true, &d1, &d2).is_ok());
    assert_eq!(
        validate_event_times(true, &d1, &d1),
        Err(ModelError::EndNotAfterStart)
    );
    assert_eq!(
        validate_event_times(true, &at("2026-12-01T00:00:00Z"), &d2),
        Err(ModelError::AllDayMismatch)
    );
    assert_eq!(
        validate_event_times(false, &d1, &d2),
        Err(ModelError::AllDayMismatch)
    );
}

#[test]
fn time_zone_must_be_iana_or_absent() {
    assert!(validate_time_zone(None).is_ok());
    assert!(validate_time_zone(Some("Europe/Kyiv")).is_ok());
    assert_eq!(
        validate_time_zone(Some("Not/AZone")),
        Err(ModelError::UnknownTimeZone("Not/AZone".to_owned()))
    );
}

#[test]
fn attendee_email_needs_an_at_sign() {
    assert!(validate_email("a@b.c").is_ok());
    assert_eq!(
        validate_email("ab.c"),
        Err(ModelError::InvalidEmail("ab.c".to_owned()))
    );
}

#[test]
fn colors_are_rrggbb() {
    assert!(validate_color("#3366cc").is_ok());
    assert!(validate_color("#3366CC").is_ok());
    for bad in ["3366cc", "#36c", "#3366cg", "#3366cc00"] {
        assert_eq!(
            validate_color(bad),
            Err(ModelError::InvalidColor(bad.to_owned()))
        );
    }
}

#[test]
fn override_wins_over_provider_color() {
    assert_eq!(effective_color("#111111", None), "#111111");
    assert_eq!(effective_color("#111111", Some("#222222")), "#222222");
}
