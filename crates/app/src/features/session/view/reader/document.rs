//! Resolve only the text views the transcript actually displays. A list row
//! can contain more than one native Markdown view, each with its own offsets.

use gentle_core::markdown::SegmentKind;
use gpui_kit::base::text::CaretAffinity;
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;

use super::super::{
    Block, GroupRow, Item, OUTPUT, ensure_markdown_block, fold_key, has_mermaid, segment_source,
};
use super::{Cursor, Reader, SessionView};

impl SessionView {
    fn reader_parts(&mut self, ix: usize, cx: &mut Context<Self>) -> Vec<Entity<TextViewState>> {
        let mut parts = Vec::new();
        if matches!(self.list.group(ix), Some(GroupRow::Hidden | GroupRow::Summary)) {
            return parts;
        }
        let item = &self.transcript.items[ix];
        if let Some(bubble) = self.prepared_user(ix, item) {
            let open = self.expanded.contains(&fold_key(ix, 0, OUTPUT));
            if !bubble.visible(open).trim().is_empty() {
                parts.push(bubble.reader_state(open, cx).clone());
            }
        } else if let Item::Assistant {
            blocks,
            streaming: false,
            ..
        } = item
        {
            for (bi, block) in blocks.iter().enumerate() {
                let Block::Text(text) = block else {
                    continue;
                };
                if text.is_empty() || has_mermaid(text) {
                    continue;
                }
                let key = (ix, bi);
                if let Some(segments) = self.markdown_segments(key, text) {
                    for segment in segments {
                        let key = (ix, bi, segment.range.start);
                        let segment = segment_source(
                            &text[segment.range],
                            segment.kind == SegmentKind::Code,
                            self.expanded_code.contains(&key),
                        );
                        parts.push(self.hint_layout.segment(key, &segment.source, cx));
                    }
                } else {
                    // A search can reach a reply before the virtual list has
                    // ever laid it out. The row will reuse this same state.
                    ensure_markdown_block(&mut self.markdown, key, (text, 0), cx);
                    parts.push(self.markdown[&key].0.clone());
                }
            }
        }
        parts
    }

    pub(super) fn first_visible_text(&mut self, cx: &mut Context<Self>) -> Option<Cursor> {
        let list = self.list.state();
        let viewport = list.viewport_bounds();
        let first = list.logical_scroll_top().item_ix.saturating_sub(1);
        for item in first..self.transcript.items.len() {
            let row = list.bounds_for_item(item + 1)?;
            if row.top() >= viewport.bottom() {
                break;
            }
            if row.bottom() <= viewport.top() || row.size.height <= px(0.) {
                continue;
            }
            for (part, entity) in self.reader_parts(item, cx).into_iter().enumerate() {
                let state = entity.read(cx);
                if state.is_parsing() {
                    continue;
                }
                let text = state.rendered_text();
                let bounds = state.bounds().intersect(&viewport);
                let mut y = bounds.top() + px(1.);
                // Use the left edge of the first unmasked line, including
                // inside a paragraph that starts above the viewport.
                while y < bounds.bottom() {
                    let probe = point(bounds.left() + px(0.5), y);
                    if let Some(hit) = state.source_offset_for_point(probe)
                        && hit.atom().is_none()
                        && let Some(caret) = state.bounds_for_source_offset(
                            hit.offset(),
                            CaretAffinity::Downstream,
                        )
                        && caret.top() >= viewport.top()
                        && caret.bottom() <= viewport.bottom()
                        && let Some(rest) = text.source().get(hit.offset()..)
                        && let Some(c) = rest.chars().next()
                        && let Some(range) =
                            text.range_for_source(hit.offset()..hit.offset() + c.len_utf8())
                        && let Some(first) = text.as_str()[range.start..]
                            .split('\n')
                            .next()
                            .and_then(|line| line.find(|c: char| !c.is_whitespace()))
                    {
                        return Some(Cursor {
                            item,
                            part,
                            entity,
                            text,
                            hit: None,
                            visual: false,
                            anchor: None,
                            head: range.start + first,
                            preferred_x: None,
                            pending_step: None,
                        });
                    }
                    y += px(6.);
                }
            }
        }
        None
    }
}

impl Reader {
    // Walk from the current occurrence, revisiting the start row once to
    // wrap. The ordinal of the rendered part matters inside a segmented reply.
    pub(super) fn find(
        &mut self,
        back: bool,
        view: &mut SessionView,
        cx: &mut Context<SessionView>,
    ) {
        let count = view.transcript.items.len();
        if count == 0 || self.query.is_empty() {
            return;
        }
        let Ok(needle) = regex::RegexBuilder::new(&regex::escape(&self.query))
            .case_insensitive(true)
            .build()
        else {
            return;
        };
        let list = view.list.state();
        let top = list.logical_scroll_top().item_ix.saturating_sub(1);
        let previous = self
            .cursor
            .as_ref()
            .and_then(|c| c.hit.as_ref().map(|hit| (c.item, c.part, hit.start)));
        let start = previous.map_or(top.min(count - 1), |p| p.0);
        self.invalidate(0, cx);
        let steps = count + usize::from(previous.is_some());
        for step in 0..steps {
            let item = if back {
                (start + count - step) % count
            } else {
                (start + step) % count
            };
            let mut parts = view
                .reader_parts(item, cx)
                .into_iter()
                .enumerate()
                .collect::<Vec<_>>();
            if back {
                parts.reverse();
            }
            for (part, entity) in parts {
                let state = entity.read(cx);
                if state.is_parsing() {
                    continue;
                }
                let text = state.rendered_text();
                let found = {
                    let mut matches = needle.find_iter(text.as_str()).filter(|m| {
                        step != 0
                            || previous.is_none_or(|(_, p, at)| {
                                if back {
                                    (part, m.start()) < (p, at)
                                } else {
                                    (part, m.start()) > (p, at)
                                }
                            })
                    });
                    let hit = if back { matches.last() } else { matches.next() };
                    hit.map(|m| m.range())
                };
                let Some(range) = found else {
                    continue;
                };
                let cursor = Cursor {
                    item,
                    part,
                    entity,
                    text,
                    head: range.start,
                    preferred_x: None,
                    pending_step: None,
                    hit: Some(range),
                    visual: false,
                    anchor: None,
                };
                let viewport = list.viewport_bounds();
                if !list.bounds_for_item(item + 1).is_some_and(|row| {
                    row.top() < viewport.bottom() && row.bottom() > viewport.top()
                }) {
                    list.scroll_to(ListOffset {
                        item_ix: item + 1,
                        offset_in_item: px(0.),
                    });
                }
                cursor.paint(true, cx);
                self.cursor = Some(cursor);
                return;
            }
        }
        self.missed = true;
    }
}
