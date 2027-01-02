//! Literal search in the retained grid. Never send the prompt to the PTY.

use super::{Cell, Column, CopyMode, Crosswords, KeyDownEvent, Line, Listener, Pos, Wide};

#[derive(Default)]
pub(in crate::features::terminal) struct Search {
    input: Option<String>,
    query: String,
    missed: bool,
}

impl Search {
    pub(in crate::features::terminal) fn prompt(&self) -> Option<String> {
        if self.missed {
            Some(format!("/{} ∅", self.query))
        } else {
            self.input.as_ref().map(|s| format!("/{s}▏"))
        }
    }

    pub(super) fn handle(
        &mut self,
        event: &KeyDownEvent,
        mode: &mut CopyMode,
        term: &mut Crosswords<Listener>,
    ) -> bool {
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let mods = &ks.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return self.input.is_some();
        }
        self.missed = false;
        let initial = self.input.is_some();
        if let Some(input) = &mut self.input {
            match key {
                "escape" => self.input = None,
                "backspace" => {
                    input.pop();
                }
                "space" => input.push(' '),
                "enter" => {
                    if !input.is_empty() {
                        self.query = std::mem::take(input);
                    }
                    self.input = None;
                }
                _ => {
                    let text = ks.key_char.as_deref().unwrap_or(key);
                    if text.chars().count() == 1 && !text.chars().any(char::is_control) {
                        input.push_str(text);
                    }
                }
            }
            if key != "enter" {
                return true;
            }
        } else if key == "/" || ks.key_char.as_deref() == Some("/") {
            mode.pending_g = false;
            self.input = Some(String::new());
            return true;
        } else if !matches!(key, "n" | "N") {
            return false;
        }
        mode.pending_g = false;
        if !self.query.is_empty() {
            let start = mode.cursor.position(term);
            let back = !initial && (mods.shift || key == "N");
            if let Some(pos) = find(term, start, &self.query, back, initial) {
                mode.clear_expired_selection(term);
                mode.cursor = Cell::at(term, pos);
                mode.refresh(term);
            } else {
                self.missed = true;
            }
        }
        true
    }
}

// Keep only one logical line in memory. Map UTF-8 byte indices back to grid
// positions so a match can span soft wraps and double-width characters.
fn find(
    term: &Crosswords<Listener>,
    start: Pos,
    query: &str,
    back: bool,
    initial: bool,
) -> Option<Pos> {
    let mut line = String::new();
    let mut cells = Vec::new();
    let mut wrap = None;
    let mut previous = None;
    let last = term.screen_lines() as i32 - 1;
    for row in -(term.history_size() as i32)..=last {
        let squares = &term.grid[Line(row)].inner;
        for (col, cell) in squares.iter().take(term.columns()).enumerate() {
            if !matches!(cell.wide(), Wide::Spacer) {
                cells.push((line.len(), Pos::new(Line(row), Column(col))));
                line.push(cell.c());
            }
        }
        if row != last && squares[term.columns() - 1].wrapline() {
            continue;
        }
        for (index, _) in line.trim_end_matches([' ', '\0']).match_indices(query) {
            let pos = cells[cells.binary_search_by_key(&index, |c| c.0).ok()?].1;
            let before = (pos.row.0, pos.col.0) < (start.row.0, start.col.0);
            if back {
                if before {
                    previous = Some(pos);
                }
                wrap = Some(pos);
            } else if !before && (initial || pos != start) {
                return Some(pos);
            } else {
                wrap.get_or_insert(pos);
            }
        }
        line.clear();
        cells.clear();
    }
    previous.or(wrap)
}
