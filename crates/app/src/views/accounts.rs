//! The accounts panel (FR-001 … FR-007; spec US1 scenario 3): connected accounts with their
//! status, Connect Microsoft or Google, Reconnect, Disconnect after confirmation, and why a
//! connection failed.

use astro_core::ipc::{AccountErrorReason, Command};
use astro_core::model::{AccountKind, AccountStatus, Provider};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, Styled, TestSupportExt, div,
};

use super::CalendarApp;
use crate::i18n;

fn reason_key(reason: AccountErrorReason) -> &'static str {
    match reason {
        AccountErrorReason::Cancelled => "accounts.error.cancelled",
        AccountErrorReason::ConsentRequired => "accounts.error.consent_required",
        AccountErrorReason::MissingScopes => "accounts.error.missing_scopes",
        AccountErrorReason::Network => "accounts.error.network",
        AccountErrorReason::NotConfigured => "accounts.error.not_configured",
        AccountErrorReason::Other => "accounts.error.other",
    }
}

impl CalendarApp {
    pub(super) fn render_accounts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let accounts = self.accounts.iter().map(|account| {
            let id = account.id;
            let kind = match account.kind {
                Some(AccountKind::Work) => Some(i18n::text("accounts.kind.work")),
                Some(AccountKind::Personal) => Some(i18n::text("accounts.kind.personal")),
                None => None,
            };
            let status = match account.status {
                AccountStatus::Active => None,
                AccountStatus::ReauthRequired => {
                    Some(i18n::text("accounts.status.reauth_required"))
                }
                AccountStatus::ConsentRequired => Some(format!(
                    "{} {}",
                    i18n::text("accounts.status.consent_required"),
                    i18n::text("accounts.error.consent_required")
                )),
            };
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .truncate()
                        .child(account.display_name.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(match kind {
                            Some(kind) => format!("{} · {kind}", account.email),
                            None => account.email.clone(),
                        }),
                )
                .children(status.map(|text| div().text_xs().text_color(theme.warning).child(text)))
                .children(
                    self.sync_states
                        .iter()
                        .find(|(account, _)| *account == id)
                        .and_then(|(_, state)| state.last_error.clone())
                        .map(|error| {
                            div()
                                .id(format!("sync-error-{id}"))
                                .test_support()
                                .text_xs()
                                .text_color(theme.danger)
                                .child(rust_i18n::t!("sync.error", error = error).into_owned())
                        }),
                )
                .when(account.status != AccountStatus::Active, |d| {
                    d.child(
                        Button::new(format!("reconnect-{id}"))
                            .label(i18n::text("accounts.reconnect"))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| this.reconnect(id, cx))),
                    )
                })
                .map(|d| {
                    if self.confirm_disconnect == Some(id) {
                        d.child(
                            div().text_xs().child(
                                rust_i18n::t!(
                                    "accounts.disconnect_question",
                                    email = account.email.clone()
                                )
                                .into_owned(),
                            ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new(format!("disconnect-confirm-{id}"))
                                        .label(i18n::text("accounts.disconnect"))
                                        .small()
                                        .danger()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.confirm_disconnect = None;
                                            this.send_or_report(
                                                Command::DisconnectAccount { account_id: id },
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("disconnect-cancel-{id}"))
                                        .label(i18n::text("common.cancel"))
                                        .small()
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_disconnect = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                    } else {
                        d.child(
                            Button::new(format!("disconnect-{id}"))
                                .label(i18n::text("accounts.disconnect"))
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_disconnect = Some(id);
                                    cx.notify();
                                })),
                        )
                    }
                })
        });

        let problem = self.account_problem.as_ref().map(|problem| {
            let text = if problem.reason == AccountErrorReason::Other {
                rust_i18n::t!("accounts.error.other", detail = problem.detail.clone()).into_owned()
            } else {
                i18n::text(reason_key(problem.reason))
            };
            let text = match problem.account_id {
                Some(id) => match self.accounts.iter().find(|a| a.id == id) {
                    Some(account) => format!("{}: {text}", account.email),
                    None => text,
                },
                None => text,
            };
            div().text_xs().text_color(theme.danger).child(text)
        });

        v_flex()
            .flex_none()
            .p_3()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(div().text_sm().child(i18n::text("sidebar.accounts")))
            .children(accounts)
            .child(
                Button::new("connect-microsoft")
                    .label(i18n::text("accounts.connect_microsoft"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.connect(Provider::Microsoft, cx))),
            )
            .child(
                Button::new("connect-google")
                    .label(i18n::text("accounts.connect_google"))
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.connect(Provider::Google, cx))),
            )
            .children(problem)
            .when(!self.connected, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(i18n::text("daemon.disconnected")),
                )
            })
    }
}
