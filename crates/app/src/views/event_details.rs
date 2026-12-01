//! The people of an event and the answer to an invitation (FR-019, FR-021).

use astro_core::ipc::Command;
use astro_core::model::{Attendee, Event, Response};
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, TestSupportExt,
    div,
};

use super::CalendarApp;
use crate::i18n;

fn response_key(response: Response) -> &'static str {
    match response {
        Response::Accepted => "response.accepted",
        Response::Declined => "response.declined",
        Response::Tentative => "response.tentative",
        Response::NeedsAction => "response.needs_action",
        Response::Organizer => "response.organizer",
        Response::None => "response.none",
    }
}

/// Whether the user was invited, so Accept and Decline make sense (FR-019): the event has an
/// answer of the user's own, and the user is not its organiser.
pub fn is_invitation(event: &Event) -> bool {
    matches!(
        event.my_response,
        Response::NeedsAction | Response::Accepted | Response::Declined | Response::Tentative
    )
}

impl CalendarApp {
    /// FR-019: the answer goes through the queue like every change.
    fn respond(&mut self, event_id: i64, response: Response, cx: &mut Context<Self>) {
        match self.store.queue_respond(event_id, response) {
            Ok(_) => {
                self.link.send(&Command::ChangesQueued).ok();
                self.reload();
            }
            Err(e) => eprintln!("astro-calendar: cannot save the answer: {e}"),
        }
        cx.notify();
    }

    /// The organiser, the guests and the user's own answer (FR-021).
    pub(super) fn render_people(
        &self,
        event: &Event,
        attendees: &[Attendee],
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let person = |attendee: &Attendee| match &attendee.name {
            Some(name) if !name.is_empty() => format!("{name} <{}>", attendee.email),
            _ => attendee.email.clone(),
        };
        let organizer = event.organizer_email.as_ref().map(|email| {
            let name = attendees
                .iter()
                .find(|a| a.email.eq_ignore_ascii_case(email))
                .map_or_else(|| email.clone(), person);
            div()
                .id("event-organizer")
                .test_support()
                .text_sm()
                .child(format!("{}: {name}", i18n::text("event.organizer")))
        });
        let guests: Vec<_> = attendees
            .iter()
            .filter(|a| !a.is_organizer)
            .map(|a| {
                h_flex()
                    .id(format!("event-attendee-{}", a.email))
                    .test_support()
                    .gap_2()
                    .text_sm()
                    .child(person(a))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(i18n::text(response_key(a.response))),
                    )
            })
            .collect();
        let has_guests = !guests.is_empty();
        let mine = is_invitation(event).then(|| {
            div()
                .id("event-my-response")
                .test_support()
                .text_sm()
                .child(format!(
                    "{}: {}",
                    i18n::text("event.my_response"),
                    i18n::text(response_key(event.my_response))
                ))
        });
        v_flex()
            .gap_1()
            .children(organizer)
            .children(has_guests.then(|| {
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(i18n::text("event.guests"))
            }))
            .children(guests)
            .children(mine)
            .into_any_element()
    }

    /// Accept and Decline for invitations (FR-019); the current answer is selected.
    pub(super) fn render_response_buttons(
        &self,
        event: &Event,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !is_invitation(event) {
            return None;
        }
        let id = event.id;
        let current = event.my_response;
        let button = |element: &'static str, key: &'static str, response: Response| {
            Button::new(element)
                .label(i18n::text(key))
                .small()
                .outline()
                .selected(current == response)
                .on_click(cx.listener(move |this, _, _, cx| this.respond(id, response, cx)))
        };
        Some(
            h_flex()
                .gap_2()
                .child(button("event-accept", "event.accept", Response::Accepted))
                .child(button("event-decline", "event.decline", Response::Declined))
                .into_any_element(),
        )
    }
}
