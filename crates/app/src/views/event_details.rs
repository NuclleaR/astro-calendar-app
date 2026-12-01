//! The people of an event and the answer to an invitation (FR-019, FR-021).

use astro_core::model::{Attendee, Event};
use gpui_kit::{AnyElement, Context, IntoElement, div};

use super::CalendarApp;

impl CalendarApp {
    /// The organiser, the guests and the user's own answer (FR-021).
    pub(super) fn render_people(
        &self,
        _event: &Event,
        _attendees: &[Attendee],
        _cx: &Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }

    /// Accept and Decline for invitations (FR-019).
    pub(super) fn render_response_buttons(
        &self,
        _event: &Event,
        _cx: &Context<Self>,
    ) -> Option<AnyElement> {
        None
    }
}
