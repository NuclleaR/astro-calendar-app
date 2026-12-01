//! T070: organiser, guests and the answer to an invitation in the event details (FR-019 …
//! FR-021).

mod support;

use std::path::PathBuf;

use astro_core::ipc::Command;
use astro_core::model::{
    AccountKind, Attendee, ChangeOp, EventKind, EventTime, NewAccount, NewCalendar, NewEvent,
    Provider, Response,
};
use astro_core::store::Store;
use gpui_kit::TestAppContext;
use jiff::Timestamp;
use support::{
    click, fake_daemon, open, open_event, received, shown, type_into, unique_dir, wait_connected,
};

fn at(text: &str) -> EventTime {
    EventTime::At(text.parse::<Timestamp>().unwrap())
}

fn attendee(email: &str, response: Response, is_self: bool, is_organizer: bool) -> Attendee {
    Attendee {
        email: email.to_owned(),
        name: None,
        response,
        is_self,
        is_organizer,
    }
}

struct Fixture {
    path: PathBuf,
    account: i64,
    invitation: i64,
    own: i64,
}

/// An invitation from boss@example.com and an event the user organises, both with Ann.
fn fixture() -> Fixture {
    let path = unique_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Microsoft,
            kind: Some(AccountKind::Work),
            remote_user_id: "u1".to_owned(),
            email: "me@example.com".to_owned(),
            display_name: "Me".to_owned(),
        })
        .unwrap();
    let calendar = store
        .upsert_calendar(
            account,
            &NewCalendar {
                remote_id: "Work".to_owned(),
                name: "Work".to_owned(),
                provider_color: "#3366cc".to_owned(),
                writable: true,
                default_reminders: None,
            },
        )
        .unwrap();
    let mut invitation = NewEvent::timed(
        Some("inv".to_owned()),
        EventKind::Single,
        "Planning",
        at("2026-12-02T09:00:00Z"),
        at("2026-12-02T10:00:00Z"),
    );
    invitation.organizer_email = Some("boss@example.com".to_owned());
    invitation.my_response = Response::NeedsAction;
    let invitation = store
        .apply_remote_event(
            calendar,
            &invitation,
            &[
                attendee("boss@example.com", Response::Accepted, false, true),
                attendee("me@example.com", Response::NeedsAction, true, false),
                attendee("ann@example.com", Response::Accepted, false, false),
            ],
        )
        .unwrap()
        .unwrap();
    let mut own = NewEvent::timed(
        Some("own".to_owned()),
        EventKind::Single,
        "Review",
        at("2026-12-03T09:00:00Z"),
        at("2026-12-03T10:00:00Z"),
    );
    own.organizer_email = Some("me@example.com".to_owned());
    own.my_response = Response::Organizer;
    let own = store
        .apply_remote_event(
            calendar,
            &own,
            &[attendee(
                "ann@example.com",
                Response::Tentative,
                false,
                false,
            )],
        )
        .unwrap()
        .unwrap();
    Fixture {
        path,
        account,
        invitation,
        own,
    }
}

#[gpui_kit::test]
fn details_show_the_organiser_the_guests_and_my_answer(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.invitation);
    assert!(shown(cx, window, "event-organizer"));
    assert!(shown(cx, window, "event-attendee-ann@example.com"));
    assert!(shown(cx, window, "event-my-response"));
}

#[gpui_kit::test]
fn accept_and_decline_appear_only_for_invitations(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.invitation);
    assert!(shown(cx, window, "event-accept"));
    assert!(shown(cx, window, "event-decline"));

    open_event(cx, window, &app, f.own);
    assert!(!shown(cx, window, "event-accept"));
    assert!(!shown(cx, window, "event-decline"));
}

#[gpui_kit::test]
fn accepting_queues_the_answer_and_tells_the_daemon(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    wait_connected(cx, &app);
    open_event(cx, window, &app, f.invitation);
    click(cx, window, "event-accept");

    let store = Store::open(&f.path).unwrap();
    let changes = store.pending_changes(f.account).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].op, ChangeOp::Respond);
    assert_eq!(changes[0].response(), Some(Response::Accepted));
    assert_eq!(
        store.event(f.invitation).unwrap().unwrap().my_response,
        Response::Accepted
    );
    assert!(received(&commands, &Command::ChangesQueued));
}

#[gpui_kit::test]
fn the_form_adds_guests(cx: &mut TestAppContext) {
    let f = fixture();
    let (socket, _commands) = fake_daemon();
    let (window, app) = open(cx, &f.path, socket);
    open_event(cx, window, &app, f.own);
    click(cx, window, "event-edit");
    type_into(cx, window, "event-attendees", ", bob@example.com");
    click(cx, window, "event-save");

    let store = Store::open(&f.path).unwrap();
    let changes = store.pending_changes(f.account).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].draft().unwrap().attendees,
        vec!["ann@example.com".to_owned(), "bob@example.com".to_owned()]
    );
}
