//! Keyboard navigation of the session's existing virtualized transcript.

use gpui_kit::*;

use super::{Block, GroupRow, Item, Row, SessionView, hints::Hints, language};
use crate::features::session::Abort;

#[derive(Default)]
pub(in crate::features::session) struct Browse {
    pub(super) pending_g: bool,
    pub(super) reader: super::reader::Reader,
    pub(super) hints: Option<Hints>,
    pub(in crate::features::session) hint_key_down: bool,
    // Only the history request joined by gg or G may override its anchor.
    pub(in crate::features::session) jump_epoch: Option<u64>,
}

impl SessionView {
    pub(crate) fn browse_focused(&self, window: &Window) -> bool {
        self.browse.is_some() && self.focus_handle.is_focused(window)
    }

    pub(in crate::features::session) fn clear_browse(&mut self, cx: &mut Context<Self>) {
        if let Some(mut browse) = self.browse.take() {
            browse.reader.invalidate(0, cx);
            self.remeasure_live_reply();
            cx.emit(crate::features::session::SessionEvent::BrowseFocusChanged);
        }
    }

    pub(in crate::features::session) fn leave_browse(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_browse(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    // Only browse mode shows a plain-text preview of the unfinished answer.
    fn remeasure_live_reply(&mut self) {
        if let Some(ix) = self.transcript.streaming_item() {
            self.list.remeasure_items(ix..ix + 1);
        }
    }

    // Search loaded rows, not just the ones the virtual list has measured.
    // Inside a reply, rewind it; at its start, look strictly above it.
    fn previous_reply_row(&self, top: &ListOffset) -> usize {
        let end = top.item_ix + usize::from(top.offset_in_item > px(0.));
        (1..end)
            .rev()
            .find(|&row| {
                let Some(Row::Item(ix)) = self.list.row(row) else {
                    return false;
                };
                if matches!(self.list.group(ix), Some(GroupRow::Hidden | GroupRow::Summary)) {
                    return false;
                }
                matches!(
                    &self.transcript.items[ix],
                    Item::Assistant { blocks, .. }
                        if blocks.iter().any(|block| {
                            matches!(block, Block::Text(text) if !text.trim().is_empty())
                        })
                )
            })
            .unwrap_or(0)
    }

    pub(in crate::features::session) fn cancel_reply_jump(&mut self) {
        if let Some(browse) = &mut self.browse {
            browse.jump_epoch = None;
        }
    }

    pub(in crate::features::session) fn rewind_prepend(&self, added: usize) {
        // Row one was the first loaded item before the prepend. Search only
        // the new prefix, using the same folding rules as a local gg.
        let before = ListOffset {
            item_ix: added + 1,
            offset_in_item: px(0.),
        };
        self.list.state().scroll_to(ListOffset {
            item_ix: self.previous_reply_row(&before),
            offset_in_item: px(0.),
        });
    }

    pub(in crate::features::session) fn browse_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &key.modifiers;
        if self.browse.is_none() {
            if !m.alt || m.control || m.platform || m.shift || key.key != "v" {
                return false;
            }
            // The session itself and the transcript's rendered text may own
            // the keyboard. A different panel or popup must keep its keys.
            let reading = self.transcript_focus.is_focused(window)
                || (self.transcript_focus.contains_focused(window, cx)
                    && window
                        .context_stack()
                        .last()
                        .is_some_and(|context| context.contains("TextView")));
            if !(self.composer.focus_handle(cx).is_focused(window)
                || self.focus_handle.is_focused(window)
                || reading)
                || window.has_pending_keystrokes()
                || !self.extension.dialogs.is_empty()
                || self.live.model_picker
                || self.live.history_picker
                || self.live.effort_picker
                || self.live.profile_picker
                || self.live.permission_picker
                || self.live.review_picker
                || self.live.link_menu.is_some()
                || self.usage.context_details_open
                || self.genui.expanded().is_some()
                || self.slash_menu_open(cx)
                || self.path_menu_showing
            {
                return false;
            }
            // Move the input target, not the caret. Even IME and paste must
            // no longer reach the draft while reading.
            self.browse = Some(Browse::default());
            self.remeasure_live_reply();
            window.focus(&self.focus_handle, cx);
            cx.emit(crate::features::session::SessionEvent::BrowseFocusChanged);
            cx.notify();
            return true;
        }
        if !self.focus_handle.is_focused(window) || !self.extension.dialogs.is_empty() {
            return false;
        }
        if key.key != "f"
            && let Some(browse) = &mut self.browse
        {
            browse.hint_key_down = false;
        }
        if !m.platform
            && !m.alt
            && !m.control
            && key.key != "escape"
            && self.reader_key(key, window, cx)
        {
            return true;
        }
        if !m.modified() && !m.shift && key.key != "escape" && self.hint_key(key, window, cx) {
            return true;
        }
        let Some(browse) = self.browse.as_mut() else {
            return false;
        };
        let pending_g = std::mem::take(&mut browse.pending_g);
        if m.platform || m.alt {
            return false;
        }
        let state = self.list.state();
        let page = state.viewport_bounds().size.height;
        let line = window.line_height();
        let delta = match (m.control, m.shift, key.key.as_str()) {
            (false, false, "escape") => {
                // Use the same held-key and settling protection as dialogs.
                self.abort(&Abort, window, cx);
                return true;
            }
            (false, false, "i") => {
                self.leave_browse(window, cx);
                return true;
            }
            (false, false, "g") if !pending_g => {
                browse.pending_g = true;
                return true;
            }
            (false, false, "g") => {
                let row = self.previous_reply_row(&state.logical_scroll_top());
                self.on_user_scroll(cx);
                let target = ListOffset {
                    item_ix: row,
                    offset_in_item: px(0.),
                };
                let oldest = row > 0 && self.previous_reply_row(&target) == 0;
                state.scroll_to(target);
                if row == 0 {
                    // No reply left to land on: cross the seam once.
                    self.request_previous_reply(cx);
                } else if oldest {
                    // We just reached the oldest reply. Fetch behind it, but
                    // let ordinary anchor restoration keep this reply in view.
                    self.history_scroll(true, false, cx);
                }
                cx.notify();
                return true;
            }
            (_, false, "home") => {
                state.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                None
            }
            (false, true, "g") | (false, _, "G") | (false, false, "end") => {
                self.on_user_scroll(cx);
                self.request_live_end(cx);
                cx.notify();
                return true;
            }
            (false, false, "j" | "down") => Some(line),
            (false, false, "k" | "up") => Some(-line),
            (true, false, "d") => Some(page * 0.5),
            (true, false, "u") => Some(-page * 0.5),
            (true, false, "f") | (false, false, "pagedown") => Some(page),
            (true, false, "b") | (false, false, "pageup") => Some(-page),
            _ => return !m.control,
        };
        self.on_user_scroll(cx);
        if let Some(delta) = delta {
            state.scroll_by(delta);
            // Wheel events use the opposite sign to ListState offsets.
            self.page_on_scroll(-delta, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn render_browse(&self, cx: &App) -> Option<AnyElement> {
        self.browse.as_ref()?;
        Some(
            div()
                .debug_selector(|| "browse-mode".into())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("browse-chat-frame")
                        .debug_selector(|| "browse-chat-frame".into())
                        .role(Role::Group)
                        .aria_label(language::text(cx, "session.view.browse_mode"))
                        .size_full(),
                )
                .into_any_element(),
        )
    }
}
