//! Horizontal and word motions in the rendered paragraph. Indices are always
//! UTF-8 boundaries; the head never lands on the final block separator.

use gpui_kit::{App, Keystroke};

use super::Cursor;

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
            self.paint(true, cx);
        }
    }
}
