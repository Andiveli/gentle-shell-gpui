//! Search and character selection address the same rendered text that mouse
//! selection copies, never the Markdown source or an agent's hidden payload.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::text::{RangeHighlight, RenderedText, TextViewState};
use gpui_kit::*;

use super::{SessionView, language, ui, vertical::Direction};

mod document;
mod motion;

#[derive(Default)]
pub(super) struct Reader {
    input: Option<String>,
    query: String,
    missed: bool,
    cursor: Option<Cursor>,
}

struct Cursor {
    item: usize,
    part: usize,
    entity: Entity<TextViewState>,
    text: RenderedText,
    hit: Option<Range<usize>>,
    visual: bool,
    // UTF-8 boundaries of the first bytes of the two included characters.
    anchor: Option<usize>,
    head: usize,
    preferred_x: Option<Pixels>,
    pending_step: Option<Rc<()>>,
}

impl Cursor {
    fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        let last = anchor.max(self.head);
        let end = last + self.text.as_str().get(last..)?.chars().next()?.len_utf8();
        Some(anchor.min(self.head)..end)
    }

    fn paint(&self, reveal: bool, cx: &mut App) {
        let mut marks = Vec::new();
        if let Some(hit) = &self.hit {
            marks.push(RangeHighlight::new(hit.clone(), ui::warning().opacity(0.35)));
        }
        if let Some(range) = self.selection() {
            marks.push(RangeHighlight::new(range, ui::accent().opacity(0.28)));
        }
        if self.visual
            && let Some(c) = self.text.as_str()[self.head..].chars().next()
        {
            let caret = self.head..self.head + c.len_utf8();
            marks.push(RangeHighlight::new(caret, ui::petal().opacity(0.72)));
        }
        self.entity.update(cx, |state, cx| {
            if state.rendered_text() != self.text
                || state.set_range_highlights(marks, cx).is_err()
            {
                return;
            }
            if reveal {
                let _ = state.reveal_range(self.head..self.head, cx);
            }
        });
    }
}

impl Reader {
    pub(super) fn invalidate(&mut self, from: usize, cx: &mut App) {
        if self.cursor.as_ref().is_some_and(|c| c.item >= from)
            && let Some(cursor) = self.cursor.take()
        {
            cursor
                .entity
                .update(cx, |state, cx| state.clear_range_highlights(cx));
        }
        self.missed = false;
    }

    fn cancel_visual(&mut self, cx: &mut App) -> bool {
        let Some(cursor) = self.cursor.as_mut().filter(|c| c.visual) else {
            return false;
        };
        cursor.pending_step = None;
        if cursor.anchor.take().is_some() {
            cursor.paint(false, cx);
        } else {
            self.return_to_browse(cx);
        }
        true
    }

    fn return_to_browse(&mut self, cx: &mut App) {
        if let Some(cursor) = &mut self.cursor
            && let Some(hit) = &cursor.hit
        {
            // Leave the search result in place for n/N after exiting visual mode.
            cursor.anchor = None;
            cursor.visual = false;
            cursor.preferred_x = None;
            cursor.head = hit.start;
            cursor.paint(false, cx);
        } else {
            self.invalidate(0, cx);
        }
    }

    fn key(
        &mut self,
        key: &Keystroke,
        view: &mut SessionView,
        window: &mut Window,
        cx: &mut Context<SessionView>,
    ) -> bool {
        let k = key.key.as_str();
        if let Some(input) = &mut self.input {
            match k {
                "enter" => {
                    if !input.is_empty() {
                        self.query = std::mem::take(input);
                        self.invalidate(0, cx);
                    }
                    self.input = None;
                    self.find(false, view, cx);
                }
                "backspace" => {
                    input.pop();
                }
                "space" => input.push(' '),
                _ => {
                    let text = key.key_char.as_deref().unwrap_or(k);
                    if text.chars().count() == 1 && !text.chars().any(char::is_control) {
                        input.push_str(text);
                    }
                }
            }
            return true;
        }
        if self.cursor.as_ref().is_some_and(|cursor| {
            let state = cursor.entity.read(cx);
            state.is_parsing() || state.rendered_text() != cursor.text
        }) {
            self.invalidate(0, cx);
        }
        if let Some(cursor) = self.cursor.as_mut().filter(|c| c.visual) {
            cursor.pending_step = None;
            match (key.modifiers.shift, k) {
                (false, "j" | "down" | "k" | "up") => {
                    let direction = if matches!(k, "j" | "down") {
                        Direction::Down
                    } else {
                        Direction::Up
                    };
                    cursor.vertical(direction, &view.list.state(), window, cx);
                }
                (false, "v" | "space") => {
                    cursor.anchor.get_or_insert(cursor.head);
                    cursor.paint(false, cx);
                }
                (false, "y") => {
                    if let Some(range) = cursor.selection() {
                        view.copy_text(cursor.text.as_str()[range].to_owned(), cx);
                        self.return_to_browse(cx);
                    }
                }
                _ => cursor.motion(key, cx),
            }
            return true;
        }
        match (key.modifiers.shift, k) {
            (false, "/") => self.input = Some(String::new()),
            (shift, "n" | "N") => self.find(shift || k == "N", view, cx),
            (false, "v") => {
                self.missed = false;
                if self.cursor.is_none() {
                    self.cursor = view.first_visible_text(cx);
                }
                if let Some(cursor) = &mut self.cursor {
                    cursor.visual = true;
                    cursor.paint(false, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

impl SessionView {
    pub(super) fn clear_reader_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(browse) = &mut self.browse {
            browse.reader.invalidate(0, cx);
        }
    }

    // Called by the session's guarded Escape handler, including key repeats.
    pub(in crate::features::session) fn cancel_reader(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(browse) = &mut self.browse else {
            return false;
        };
        let reader = &mut browse.reader;
        if reader.input.take().is_some() {
            return true;
        }
        reader.cancel_visual(cx)
    }

    pub(super) fn reader_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(browse) = &mut self.browse else {
            return false;
        };
        if browse.hints.is_some() {
            return false;
        }
        let mut reader = std::mem::take(&mut browse.reader);
        let handled = reader.key(key, self, window, cx);
        if let Some(browse) = &mut self.browse {
            browse.reader = reader;
            if handled {
                browse.pending_g = false;
                self.live.glide = None;
                cx.notify();
            }
        }
        handled
    }

    pub(super) fn render_reader(&self, cx: &App) -> Option<AnyElement> {
        let reader = &self.browse.as_ref()?.reader;
        let label = if let Some(input) = &reader.input {
            format!("/{input}▏")
        } else if let Some(cursor) = reader.cursor.as_ref().filter(|c| c.visual) {
            if cursor.anchor.is_some() {
                language::text(cx, "session.view.browse_visual").to_string()
            } else {
                language::text(cx, "session.view.browse_cursor").to_string()
            }
        } else if reader.missed {
            language::text(cx, "session.view.browse_no_match").to_string()
        } else {
            return None;
        };
        Some(
            div()
                .absolute()
                .bottom_2()
                .left_2()
                .max_w_full()
                .rounded_md()
                .bg(ui::surface())
                .text_color(ui::fg())
                .text_sm()
                .px_2()
                .py_1()
                .truncate()
                .child(label)
                .into_any_element(),
        )
    }
}
