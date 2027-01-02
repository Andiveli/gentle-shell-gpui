//! Keyboard navigation over rio's live scrollback, independent of the PTY cursor.

mod search;

pub(super) use search::Search;

use super::{
    Column, Context, Crosswords, KeyDownEvent, Line, Listener, Pos, Scroll, Selection,
    SelectionType, Side, TerminalView, Wide, Window, keys,
};

/// A buffer row stays put when more output scrolls into history.
#[derive(Clone, Copy)]
struct Cell {
    row: i64,
    col: usize,
}

fn origin(term: &Crosswords<Listener>) -> i64 {
    term.lines_evicted() as i64 + term.history_size() as i64
}

impl Cell {
    fn at(term: &Crosswords<Listener>, pos: Pos) -> Self {
        Self {
            row: origin(term) + i64::from(pos.row.0),
            col: pos.col.0,
        }
    }

    fn position(self, term: &Crosswords<Listener>) -> Pos {
        let first = -(term.history_size() as i64);
        let last = term.screen_lines() as i64 - 1;
        let row = (self.row - origin(term)).clamp(first, last);
        Pos::new(Line(row as i32), Column(self.col.min(term.columns() - 1)))
    }
}

#[derive(Clone, Copy)]
pub(super) struct CopyMode {
    cursor: Cell,
    anchor: Option<(Cell, bool)>,
    pending_g: bool,
}

// Walk glyphs, not raw cells: a wide character's spacer is never a stop.
fn adjacent(term: &Crosswords<Listener>, mut pos: Pos, back: bool) -> Option<Pos> {
    loop {
        if back {
            if pos.col.0 > 0 {
                pos.col.0 -= 1;
            } else if pos.row.0 > -(term.history_size() as i32) {
                pos.row.0 -= 1;
                pos.col.0 = term.columns() - 1;
            } else {
                return None;
            }
        } else if pos.col.0 + 1 < term.columns() {
            pos.col.0 += 1;
        } else if pos.row.0 + 1 < term.screen_lines() as i32 {
            pos.row.0 += 1;
            pos.col.0 = 0;
        } else {
            return None;
        }
        if !matches!(term.grid[pos.row].inner[pos.col.0].wide(), Wide::Spacer) {
            return Some(pos);
        }
    }
}

fn word(term: &Crosswords<Listener>, start: Pos, key: &str) -> Pos {
    let class = |p: Pos| match term.grid[p.row].inner[p.col.0].c() {
        c if c.is_whitespace() || c == '\0' => 0,
        c if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    };
    let mut pos = start;
    while let Some(next) = adjacent(term, pos, key == "b") {
        pos = next;
        let kind = class(pos);
        if kind == 0 {
            continue;
        }
        let Some(other) = adjacent(term, pos, key != "e") else {
            return pos;
        };
        let earlier = Line(other.row.0.min(pos.row.0));
        if class(other) != kind
            || (other.row != pos.row && !term.grid[earlier].inner[term.columns() - 1].wrapline())
        {
            return pos;
        }
    }
    start
}

impl CopyMode {
    pub(super) fn expired(self, term: &Crosswords<Listener>) -> bool {
        self.anchor.is_some_and(|(anchor, _)| {
            anchor.row.min(self.cursor.row) < term.lines_evicted() as i64
        })
    }

    /// Only the retained grid bounds the selection, never the viewport. When
    /// output scrolls the cursor into history, move the viewport instead.
    fn reveal_cursor(self, term: &mut Crosswords<Listener>) -> Pos {
        let mut pos = self.cursor.position(term);
        let top = -(term.display_offset() as i32);
        let bottom = top + term.screen_lines() as i32 - 1;
        let delta = pos.row.0.clamp(top, bottom) - pos.row.0;
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
        }
        if matches!(term.grid[pos.row].inner[pos.col.0].wide(), Wide::Spacer) {
            pos.col.0 = pos.col.0.saturating_sub(1);
        }
        pos
    }

    pub(super) fn refresh(self, term: &mut Crosswords<Listener>) -> Pos {
        // Clamping an evicted cursor is safe; copying its replacement row is not.
        let expired = self.expired(term);
        let pos = self.reveal_cursor(term);
        if expired {
            term.selection = None;
            return pos;
        }
        term.selection = self.anchor.map(|(anchor, lines)| {
            let anchor = anchor.position(term);
            let (start, end) = if (anchor.row.0, anchor.col.0) <= (pos.row.0, pos.col.0) {
                (anchor, pos)
            } else {
                (pos, anchor)
            };
            let kind = if lines {
                SelectionType::Lines
            } else {
                SelectionType::Simple
            };
            let mut selection = Selection::new(kind, start, Side::Left);
            selection.update(end, Side::Right);
            selection
        });
        pos
    }

    fn clear_expired_selection(&mut self, term: &mut Crosswords<Listener>) {
        if self.expired(term) {
            self.anchor = None;
            term.selection = None;
        }
    }

    fn navigate(&mut self, term: &mut Crosswords<Listener>, event: &KeyDownEvent) {
        let ks = &event.keystroke;
        let mods = &ks.modifiers;
        let pending = std::mem::take(&mut self.pending_g);
        if mods.alt || mods.platform || mods.function {
            return;
        }
        self.clear_expired_selection(term);
        let mut pos = self.reveal_cursor(term);
        let page = term.screen_lines() as i32;
        let half = (page / 2).max(1);
        let key = if ks.key_char.as_deref() == Some("$") {
            "$"
        } else {
            ks.key.as_str()
        };
        let delta = match (key, mods.shift, mods.control) {
            ("k" | "up" | "j" | "down", false, false) => {
                let up = matches!(key, "k" | "up");
                pos.row.0 += if up { -1 } else { 1 };
                let top = -(term.display_offset() as i32);
                let margin = 2.min((page - 1) / 2);
                let scroll = if up {
                    (top + margin - pos.row.0).max(0)
                } else {
                    (top + page - 1 - margin - pos.row.0).min(0)
                };
                if scroll != 0 {
                    term.scroll_display(Scroll::Delta(scroll));
                }
                0
            }
            (key @ ("w" | "b" | "e"), false, false) => {
                pos = word(term, pos, key);
                0
            }
            ("0", false, false) => {
                pos.col.0 = 0;
                0
            }
            ("4", true, false) | ("$", _, false) => {
                pos.col.0 = (0..term.columns())
                    .rfind(|&i| {
                        let cell = &term.grid[pos.row].inner[i];
                        !matches!(cell.wide(), Wide::Spacer) && !matches!(cell.c(), ' ' | '\0')
                    })
                    .unwrap_or(0);
                0
            }
            ("pageup", _, false) | ("b", false, true) => page,
            ("pagedown", _, false) | ("f", false, true) => -page,
            ("u", false, true) => half,
            ("d", false, true) => -half,
            ("g", false, false) if pending => {
                term.scroll_display(Scroll::Delta(term.history_size() as i32));
                pos.row = Line(-(term.display_offset() as i32));
                0
            }
            ("g", false, false) => {
                self.pending_g = true;
                return;
            }
            ("g", true, false) | ("G", _, false) => {
                term.scroll_display(Scroll::Bottom);
                pos.row = Line(page - 1);
                0
            }
            ("h" | "left", false, false) => {
                pos.col.0 = pos.col.0.saturating_sub(1);
                0
            }
            ("l" | "right", false, false) => {
                let wide = matches!(term.grid[pos.row].inner[pos.col.0].wide(), Wide::Wide);
                pos.col.0 += if wide { 2 } else { 1 };
                0
            }
            ("v" | "V", _, false) | ("space", false, false) => {
                let lines = mods.shift || ks.key == "V";
                self.anchor = match self.anchor {
                    Some((_, previous)) if previous == lines => None,
                    Some((anchor, _)) => Some((anchor, lines)),
                    None => Some((Cell::at(term, pos), lines)),
                };
                0
            }
            _ => return,
        };
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
            pos.row.0 -= delta;
        }
        self.cursor = Cell::at(term, pos);
        let visible = self.refresh(term);
        self.cursor = Cell::at(term, visible);
    }
}

impl TerminalView {
    pub(super) fn toggle_copy_mode(
        &mut self,
        _: &keys::ToggleCopyMode,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_first_interrupt(cx);
        self.marked = None;
        self.copy_search = Search::default();
        let mut term = self.term.lock();
        term.selection = None;
        if self.copy_mode.take().is_some() {
            term.scroll_display(Scroll::Bottom);
            drop(term);
            if let Some(text) = self.pending_setup.take() {
                self.input(text.into_bytes(), cx);
            }
        } else {
            let cursor = term.cursor();
            let top = -(term.display_offset() as i32);
            let bottom = top + term.screen_lines() as i32 - 1;
            let pos = if cursor.content == super::CursorShape::Hidden
                || !(top..=bottom).contains(&cursor.pos.row.0)
            {
                Pos::new(Line(bottom), Column(0))
            } else {
                cursor.pos
            };
            self.copy_mode = Some(CopyMode {
                cursor: Cell::at(&term, pos),
                anchor: None,
                pending_g: false,
            });
        }
        cx.notify();
    }

    pub(super) fn copy_mode_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let ks = &event.keystroke;
        if let Some(mode) = &mut self.copy_mode
            && self.copy_search.handle(event, mode, &mut self.term.lock())
        {
            cx.notify();
            return;
        }
        if ks.key == "escape" {
            self.toggle_copy_mode(&keys::ToggleCopyMode, window, cx);
        } else if let Some(mode) = &mut self.copy_mode {
            if ks.key == "y" && ks.modifiers == gpui_kit::Modifiers::none() && mode.anchor.is_some()
            {
                self.copy(&keys::Copy, window, cx);
            } else {
                mode.navigate(&mut self.term.lock(), event);
                cx.notify();
            }
        }
    }
}
