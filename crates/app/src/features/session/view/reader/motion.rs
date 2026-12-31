//! Motions in the rendered paragraph. Indices are always
//! UTF-8 boundaries; the head never lands on the final block separator.

use std::rc::Rc;

use gpui_kit::{App, Context, Keystroke, ListState, Pixels, Window, px};

use super::super::vertical::{self, Direction, Motion};
use super::{Cursor, SessionView};

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

// Word starts and ends are transitions between whitespace, word characters
// and punctuation. Skip the current boundary in the direction of travel.
fn word(text: &str, at: usize, key: &str) -> usize {
    let backwards = key == "b";
    let mut pos = at;
    loop {
        let Some(next) = (if backwards {
            text[..pos].char_indices().next_back().map(|(i, _)| i)
        } else {
            text[pos..].chars().next().map(|c| pos + c.len_utf8())
        }) else {
            return pos;
        };
        let Some(c) = text[next..].chars().next() else {
            return pos;
        };
        pos = next;
        let neighbor = if key == "e" {
            text[pos + c.len_utf8()..].chars().next()
        } else {
            text[..pos].chars().next_back()
        };
        if !c.is_whitespace() && neighbor.is_none_or(|other| class(other) != class(c)) {
            return pos;
        }
    }
}

impl Cursor {
    /// Return a scroll request only when the target needs another paint.
    /// Normal vertical movement owns the exact two-line context delta: a
    /// TextView reveal or the regular browse scroll path would override it.
    fn move_line(&mut self, dir: Direction, list: &ListState, cx: &mut App) -> Option<Pixels> {
        let state = self.entity.read(cx);
        if state.is_parsing() || state.rendered_text() != self.text {
            return None;
        }
        match vertical::step(state, list, self.head, self.preferred_x, dir) {
            Motion::Moved { offset, x, delta } => {
                self.head = offset;
                self.preferred_x = Some(x);
                if delta != px(0.) {
                    list.scroll_by(delta);
                }
                self.paint(false, cx);
                None
            }
            Motion::Boundary => None,
            Motion::NeedsPaint { delta } => Some(delta),
        }
    }

    pub(super) fn vertical(
        &mut self,
        dir: Direction,
        list: &ListState,
        window: &mut Window,
        cx: &mut Context<SessionView>,
    ) {
        let Some(delta) = self.move_line(dir, list, cx) else {
            return;
        };
        if delta != px(0.) {
            list.scroll_by(delta);
        }
        // Retry exactly once. Replacing the selection or another keystroke
        // drops its ticket, even if the new selection starts on the same byte.
        let ticket = Rc::new(());
        self.pending_step = Some(ticket.clone());
        cx.on_next_frame(window, move |view, window, cx| {
            if !view.browse_focused(window) || !view.extension.dialogs.is_empty() {
                return;
            }
            let list = view.list.state();
            if let Some(cursor) = view.browse.as_mut().and_then(|b| b.reader.cursor.as_mut())
                && cursor.anchor.is_some()
                && cursor
                    .pending_step
                    .as_ref()
                    .is_some_and(|t| Rc::ptr_eq(t, &ticket))
            {
                cursor.pending_step = None;
                let _ = cursor.move_line(dir, &list, cx);
                cx.notify();
            }
        });
    }

    pub(super) fn motion(&mut self, key: &Keystroke, cx: &mut App) {
        let text = self.text.as_str().trim_end_matches('\n');
        let at = self.head;
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let line = text[at..].split('\n').next().unwrap_or_default();
        let next = match (key.modifiers.shift, key.key.as_str()) {
            (false, "h" | "left") => text[start..at]
                .char_indices()
                .next_back()
                .map(|(i, _)| start + i),
            (false, "l" | "right") => line.char_indices().nth(1).map(|(i, _)| at + i),
            (false, "0" | "home") => Some(start),
            (true, "4") | (_, "$") | (false, "end") => {
                line.char_indices().next_back().map(|(i, _)| at + i)
            }
            (false, k @ ("w" | "b" | "e")) => Some(word(text, at, k)),
            _ => None,
        };
        if let Some(head) = next.filter(|&head| head != at) {
            self.head = head;
            self.preferred_x = None;
            self.paint(true, cx);
        }
    }
}
