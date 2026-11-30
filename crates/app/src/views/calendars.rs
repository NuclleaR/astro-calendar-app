//! The sidebar: calendars per account with visibility switches and colors (FR-011, FR-012), and
//! the accounts panel below them.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, IconName, Sizable, h_flex, v_flex};
use gpui_kit::{
    AppContext, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
};

use super::{CalendarApp, hex_color, to_hex};
use crate::i18n;

impl CalendarApp {
    /// Sets or clears a calendar's color override; it is never sent to the provider (FR-012).
    fn set_calendar_color(&mut self, id: i64, color: Option<String>, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_calendar_color(id, color.as_deref()) {
            eprintln!("astro-calendar: cannot change the calendar color: {e}");
        }
        self.reload();
        cx.notify();
    }

    /// Creates a color picker for each new calendar and drops those of removed ones.
    fn sync_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<(i64, String)> = self
            .calendars
            .iter()
            .map(|c| (c.id, c.color().to_owned()))
            .collect();
        self.pickers
            .retain(|id, _| ids.iter().any(|(calendar, _)| calendar == id));
        for (id, color) in ids {
            if self.pickers.contains_key(&id) {
                continue;
            }
            let state =
                cx.new(|cx| ColorPickerState::new(window, cx).default_value(hex_color(&color)));
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |this, _, event: &ColorPickerEvent, _, cx| {
                    let ColorPickerEvent::Change(value) = event;
                    this.set_calendar_color(id, value.map(to_hex), cx);
                },
            );
            self.pickers.insert(id, (state, subscription));
        }
    }

    pub(super) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.sync_pickers(window, cx);
        let accounts_panel = self.render_accounts(cx);
        let theme = cx.theme();
        let groups = self.accounts.iter().map(|account| {
            let calendars = self
                .calendars
                .iter()
                .filter(|c| c.account_id == account.id)
                .map(|calendar| {
                    let id = calendar.id;
                    let picker = self.pickers.get(&id).map(|(state, _)| {
                        ColorPicker::new(state)
                            .small()
                            .accessibility_label(calendar.name.clone())
                    });
                    let reset = calendar.color_override.is_some().then(|| {
                        let provider_color = hex_color(&calendar.provider_color);
                        Button::new(format!("color-reset-{id}"))
                            .icon(IconName::Undo2)
                            .xsmall()
                            .ghost()
                            .tooltip(i18n::text("calendars.reset_color"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some((state, _)) = this.pickers.get(&id) {
                                    state.update(cx, |state, cx| {
                                        state.set_value(provider_color, window, cx)
                                    });
                                }
                                this.set_calendar_color(id, None, cx);
                            }))
                    });
                    h_flex()
                        .gap_2()
                        .items_center()
                        .children(picker)
                        .child(
                            Checkbox::new(format!("calendar-visible-{id}"))
                                .checked(calendar.visible)
                                .label(calendar.name.clone())
                                .on_click(cx.listener(move |this, visible: &bool, _, cx| {
                                    this.set_calendar_visible(id, *visible, cx)
                                })),
                        )
                        .children(reset)
                });
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(account.email.clone()),
                )
                .children(calendars)
        });
        v_flex()
            .w(px(260.))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                v_flex()
                    .id("sidebar-calendars")
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .child(div().text_sm().child(i18n::text("sidebar.calendars")))
                    .children(groups),
            )
            .child(accounts_panel)
    }
}
