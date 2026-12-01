//! The questions before a change: which occurrences (FR-017), the warning about changed later
//! occurrences (FR-037) and the delete confirmation (FR-016).

use astro_core::model::{ChangeScope, EventDraft};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, TestSupportExt,
    div,
};

use super::CalendarApp;
use crate::i18n;

/// A change that waits for the user's answer.
pub(super) enum Pending {
    Update { event_id: i64, draft: EventDraft },
    Delete { event_id: i64 },
}

pub(super) enum Prompt {
    /// "This event", "this and following" or "all events" (FR-017).
    Scope(Pending),
    /// FR-037: the change drops individual changes of later occurrences.
    SeriesWarning {
        pending: Pending,
        scope: ChangeScope,
    },
    /// FR-016: delete only after confirmation.
    ConfirmDelete { event_id: i64, scope: ChangeScope },
}

const SCOPES: [(ChangeScope, &str, &str); 3] = [
    (ChangeScope::This, "scope-this", "prompt.scope.this"),
    (
        ChangeScope::Following,
        "scope-following",
        "prompt.scope.following",
    ),
    (ChangeScope::Series, "scope-series", "prompt.scope.series"),
];

impl CalendarApp {
    fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        cx.notify();
    }

    fn confirm_warning(&mut self, cx: &mut Context<Self>) {
        if let Some(Prompt::SeriesWarning { pending, scope }) = self.prompt.take() {
            self.commit(pending, scope, cx);
        }
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(Prompt::ConfirmDelete { event_id, scope }) = self.prompt.take() {
            self.commit(super::prompts::Pending::Delete { event_id }, scope, cx);
        }
    }

    pub(super) fn render_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        let cancel = Button::new("prompt-cancel")
            .label(i18n::text("common.cancel"))
            .small()
            .outline()
            .on_click(cx.listener(|this, _, _, cx| this.cancel_prompt(cx)));
        let (id, question, buttons): (&str, String, Vec<Button>) = match prompt {
            Prompt::Scope(pending) => {
                let key = match pending {
                    Pending::Update { .. } => "prompt.scope_question",
                    Pending::Delete { .. } => "prompt.scope_delete_question",
                };
                let mut buttons: Vec<Button> = SCOPES
                    .iter()
                    .map(|&(scope, id, key)| {
                        Button::new(id)
                            .label(i18n::text(key))
                            .small()
                            .outline()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.choose_scope(scope, cx)),
                            )
                    })
                    .collect();
                buttons.push(cancel);
                ("scope-prompt", i18n::text(key), buttons)
            }
            Prompt::SeriesWarning { .. } => (
                "series-warning",
                i18n::text("prompt.series_warning"),
                vec![
                    Button::new("series-warning-confirm")
                        .label(i18n::text("prompt.continue"))
                        .small()
                        .danger()
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_warning(cx))),
                    Button::new("series-warning-cancel")
                        .label(i18n::text("common.cancel"))
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_prompt(cx))),
                ],
            ),
            Prompt::ConfirmDelete { event_id, .. } => {
                let title = self
                    .store
                    .event(*event_id)
                    .ok()
                    .flatten()
                    .map(|e| Self::event_title(&e))
                    .unwrap_or_default();
                (
                    "delete-prompt",
                    rust_i18n::t!("prompt.delete_question", title = title).into_owned(),
                    vec![
                        Button::new("delete-confirm")
                            .label(i18n::text("event.delete"))
                            .small()
                            .danger()
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_delete(cx))),
                        Button::new("delete-cancel")
                            .label(i18n::text("common.cancel"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_prompt(cx))),
                    ],
                )
            }
        };
        let theme = cx.theme();
        Some(
            v_flex()
                .id(id)
                .test_support()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .child(div().text_sm().child(question))
                .child(h_flex().gap_2().flex_wrap().children(buttons))
                .into_any_element(),
        )
    }
}
