//! Unsent changes in the window (FR-032, FR-033): the "not sent" mark on events, the list of
//! conflicts and failed changes, and the conflict dialog with both versions.

use astro_core::ipc::{Command, Keep};
use astro_core::model::{ChangeOp, Event, EventSnapshot, EventSyncState, PendingChange};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div,
};

use super::CalendarApp;
use super::event_dialog::EventPanel;
use crate::i18n;

impl CalendarApp {
    /// A small mark on events whose change is not sent yet, or in conflict (FR-032).
    pub(super) fn sync_mark(event: &Event, element_id: &str) -> Option<AnyElement> {
        let (glyph, key) = match event.sync_state {
            EventSyncState::Synced => return None,
            EventSyncState::Pending => ("↑", "event.not_sent"),
            EventSyncState::Conflict => ("!", "event.conflict"),
        };
        Some(
            div()
                .id(format!("{element_id}-not-sent"))
                .aria_label(i18n::text(key))
                .test_support()
                .flex_none()
                .child(glyph)
                .into_any_element(),
        )
    }

    pub(super) fn open_conflict(&mut self, change_id: i64, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.prompt = None;
        self.panel = Some(EventPanel::Conflict(change_id));
        cx.notify();
    }

    /// FR-033: the daemon applies the choice; without it the store is changed here and the
    /// daemon sends a kept change when it runs again.
    fn resolve(&mut self, change_id: i64, keep: Keep, cx: &mut Context<Self>) {
        let command = Command::ResolveConflict {
            pending_change_id: change_id,
            keep,
        };
        if self.link.send(&command).is_err() {
            let result = match keep {
                Keep::Mine => self.store.keep_mine(change_id),
                Keep::Theirs => self.store.keep_theirs(change_id),
            };
            if let Err(e) = result {
                eprintln!("astro-calendar: cannot resolve the conflict: {e}");
            }
        }
        self.panel = None;
        self.reload();
        cx.notify();
    }

    fn dismiss_failed(&mut self, change_id: i64, cx: &mut Context<Self>) {
        if let Err(e) = self.store.dismiss_change(change_id) {
            eprintln!("astro-calendar: cannot dismiss the change: {e}");
        }
        self.reload();
        cx.notify();
    }

    fn change_title(&self, change: &PendingChange) -> String {
        self.store
            .event(change.event_id)
            .ok()
            .flatten()
            .map(|e| Self::event_title(&e))
            .unwrap_or_default()
    }

    /// Conflicts to resolve and failed changes, above the calendar (FR-033).
    pub(super) fn render_changes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.conflicts.is_empty() && self.failed.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let conflicts = self.conflicts.iter().map(|change| {
            let id = change.id;
            h_flex()
                .gap_2()
                .items_center()
                .text_sm()
                .child(
                    rust_i18n::t!("conflict.banner", title = self.change_title(change))
                        .into_owned(),
                )
                .child(
                    Button::new(format!("conflict-open-{id}"))
                        .label(i18n::text("conflict.open"))
                        .small()
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| this.open_conflict(id, cx))),
                )
        });
        let failed = self.failed.iter().map(|change| {
            let id = change.id;
            h_flex()
                .id(format!("failed-{id}"))
                .test_support()
                .gap_2()
                .items_center()
                .text_sm()
                .child(
                    rust_i18n::t!(
                        "change.failed",
                        title = self.change_title(change),
                        error = change.error.clone().unwrap_or_default()
                    )
                    .into_owned(),
                )
                .child(
                    Button::new(format!("failed-dismiss-{id}"))
                        .label(i18n::text("change.dismiss"))
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| this.dismiss_failed(id, cx))),
                )
        });
        Some(
            v_flex()
                .px_3()
                .py_1()
                .gap_1()
                .bg(theme.muted)
                .text_color(theme.foreground)
                .children(conflicts)
                .children(failed)
                .into_any_element(),
        )
    }

    fn version(&self, id: &str, title: String, snapshot: Option<&EventSnapshot>) -> AnyElement {
        let lines: Vec<String> = match snapshot {
            None => vec![i18n::text("conflict.deleted")],
            Some(snapshot) => {
                let event = Event {
                    id: 0,
                    calendar_id: 0,
                    remote_id: snapshot.event.remote_id.clone(),
                    kind: snapshot.event.kind,
                    series_remote_id: None,
                    original_start: None,
                    title: snapshot.event.title.clone(),
                    all_day: snapshot.event.all_day,
                    start: snapshot.event.start,
                    end: snapshot.event.end,
                    time_zone: None,
                    location: snapshot.event.location.clone(),
                    description: snapshot.event.description.clone(),
                    recurrence: None,
                    organizer_email: None,
                    my_response: snapshot.event.my_response,
                    reminder_minutes: None,
                    etag: None,
                    sync_state: EventSyncState::Synced,
                };
                let mut lines = vec![Self::event_title(&event), self.event_when(&event)];
                if !event.location.is_empty() {
                    lines.push(event.location.clone());
                }
                if !event.description.is_empty() {
                    lines.push(event.description.clone());
                }
                lines
            }
        };
        v_flex()
            .id(id.to_owned())
            .test_support()
            .flex_1()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .child(div().text_sm().child(title))
            .children(lines.into_iter().map(|line| div().text_sm().child(line)))
            .into_any_element()
    }

    /// Both versions side by side and the two choices (FR-033).
    pub(super) fn render_conflict(
        &mut self,
        change_id: i64,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Ok(Some(change)), Ok(Some(conflict))) = (
            self.store.pending_change(change_id),
            self.store.conflict(change_id),
        ) else {
            self.panel = None;
            return div().into_any_element();
        };
        let mine = match change.op {
            ChangeOp::Delete => None,
            _ => self
                .store
                .event(change.event_id)
                .ok()
                .flatten()
                .map(|event| EventSnapshot {
                    event: event.to_new(),
                    attendees: Vec::new(),
                }),
        };
        let mine_title = if change.op == ChangeOp::Delete {
            i18n::text("conflict.mine_delete")
        } else {
            i18n::text("conflict.mine")
        };
        let theirs = conflict.remote();
        v_flex()
            .gap_3()
            .child(div().text_lg().child(i18n::text("conflict.title")))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(self.version("conflict-mine", mine_title, mine.as_ref()))
                    .child(self.version(
                        "conflict-theirs",
                        i18n::text("conflict.theirs"),
                        theirs.as_ref(),
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("conflict-keep-mine")
                            .label(i18n::text("conflict.keep_mine"))
                            .small()
                            .primary()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve(change_id, Keep::Mine, cx)
                            })),
                    )
                    .child(
                        Button::new("conflict-keep-theirs")
                            .label(i18n::text("conflict.keep_theirs"))
                            .small()
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve(change_id, Keep::Theirs, cx)
                            })),
                    )
                    .child(
                        Button::new("conflict-later")
                            .label(i18n::text("conflict.later"))
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.panel = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }
}
