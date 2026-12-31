//! Keyboard choices for the painted conversation. Never derive a URL from
//! a substring (in particular, text in a code block is not a link).

use std::sync::{Arc, Mutex};

use gentle_core::markdown::{MarkdownPlan, SegmentKind};
use gpui_kit::base::text::{
    CaretAffinity, MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    editor_host::{BlockNode, parse_markdown},
    markdown_ast::Node,
};
use gpui_kit::*;

use super::{
    Block, Browse, GroupRow, Item, SessionView, assistant_visible, code_preview, h_flex, language,
    links, ui, v_flex,
};

// Single keys are prefix-free. A held f must never choose its own target.
const KEYS: &str = "abcdeghijklmnopqrstuvwxyz";

#[derive(PartialEq)]
enum Choice {
    Link(String),
    Code(String),
    Message(String),
}

#[derive(PartialEq)]
pub(super) struct Hints {
    viewport: Bounds<Pixels>,
    top: (usize, Pixels),
    choices: Vec<Choice>,
}

impl Browse {
    pub(in crate::features::session) fn cancel_hints(&mut self) -> bool {
        self.hints.take().is_some()
    }
}

/// Observe the same parser as TextView without replacing its inline nodes.
/// The first text leaf gives a source boundary, not the hidden destination.
#[derive(Clone, Default)]
struct Links(Arc<Mutex<Vec<(usize, String)>>>);

// Only descend through formatting that paints its children as label text.
// In particular, image alt text and link metadata are not painted text.
fn label_offset(nodes: &[Node]) -> Option<usize> {
    nodes.iter().find_map(|node| match node {
        Node::Text(text) if !text.value.trim().is_empty() => {
            text.position.as_ref().map(|position| position.start.offset)
        }
        Node::Strong(span) => label_offset(&span.children),
        Node::Emphasis(span) => label_offset(&span.children),
        Node::Delete(span) => label_offset(&span.children),
        _ => None,
    })
}

impl MarkdownPlugin for Links {
    fn name(&self) -> &str {
        "answer-hints"
    }

    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        if let Node::Link(link) = node
            && let Some(offset) = label_offset(&link.children)
            && link.url.is_ascii()
            && !link.url.contains('\\')
            && gentle_core::web::http_url(&link.url).as_ref() == Some(&link.url)
            && gentle_core::web::loadable_url(&link.url).is_some()
            && let Ok(mut links) = self.0.lock()
        {
            links.push((offset, link.url.clone()));
        }
        None
    }
}

impl SessionView {
    fn collect_hints(&self, window: &Window, cx: &App) -> Hints {
        let state = self.list.state();
        let viewport = state.viewport_bounds();
        let top = state.logical_scroll_top();
        let mut choices = Vec::new();
        let mut copies = Vec::new();
        let plans = self.segment_plans.borrow();
        for ix in top.item_ix.saturating_sub(1)..self.transcript.items.len() {
            let Some(row) = state.bounds_for_item(ix + 1) else {
                break;
            };
            if row.top() >= viewport.bottom() {
                break;
            }
            if row.bottom() <= viewport.top() || row.size.height <= px(0.) {
                continue;
            }
            // Like render_row, only offer the underlying item when it paints.
            // A folded summary has height and cached Markdown but no message.
            if matches!(self.list.group(ix), Some(GroupRow::Summary | GroupRow::Hidden))
                || !assistant_visible(&self.transcript.items[ix], self.list.thinking())
            {
                continue;
            }
            let whole = row.top() >= viewport.top() && row.bottom() <= viewport.bottom();
            let mut copyable = whole;
            if let Some(super::Prepared::Bubble(cell)) = self.list.prepared(ix) {
                // A skill row can stand for a hidden prompt, and a long bubble
                // may be folded. Never advertise the underlying payload.
                copyable &= cell.get().is_some_and(|bubble| {
                    bubble.skill.is_none()
                        && (bubble.folded.is_none()
                            || self.expanded.contains(&super::fold_key(ix, 0, super::OUTPUT)))
                });
            }
            if let Item::Assistant {
                blocks,
                streaming: false,
                ..
            } = &self.transcript.items[ix]
            {
                for (block_ix, block) in blocks.iter().enumerate() {
                    let Block::Text(text) = block else {
                        continue;
                    };
                    let key = (ix, block_ix);
                    let Some((entity, ..)) = self.markdown.get(&key) else {
                        copyable = false;
                        continue;
                    };
                    let state = entity.read(cx);
                    // Segmented code cards have their own TextViews. The whole
                    // answer state's geometry cannot be used for those cards.
                    let segmented = matches!(plans.get(&key), Some((_, MarkdownPlan::Segmented(parts)))
                        if parts.iter().any(|s| s.kind == SegmentKind::Code));
                    if super::has_mermaid(text)
                        || (segmented && !whole)
                        || (!segmented
                            && (state.is_parsing() || state.rendered_text().source() != text))
                    {
                        copyable = false;
                        continue;
                    }
                    let found = Links::default();
                    let extensions = MarkdownExtensions::default().plugin(found.clone());
                    let Ok(nodes) = parse_markdown(text, Arc::new(extensions)) else {
                        copyable = false;
                        continue;
                    };
                    if let Ok(links) = found.0.lock() {
                        for (offset, url) in links.iter() {
                            if whole
                                || state
                                    .bounds_for_source_offset(*offset, CaretAffinity::Downstream)
                                    .is_some_and(|b| {
                                        b.left() >= viewport.left()
                                            && b.left() < viewport.right()
                                            && b.top() >= viewport.top()
                                            && b.bottom() <= viewport.bottom()
                                    })
                            {
                                choices.push(Choice::Link(url.clone()));
                            }
                        }
                    }
                    for node in nodes {
                        let BlockNode::CodeBlock(code) = node else {
                            continue;
                        };
                        let body = code.code();
                        if segmented && code_preview(&body, code.lang().as_deref()).is_some() {
                            // Do not copy the hidden portion of a collapsed card.
                            copyable = false;
                        } else if whole {
                            copies.push(Choice::Code(body.to_string()));
                        }
                    }
                }
            }
            if copyable
                && let Some(text) = self.message_text(ix).filter(|s| !s.is_empty())
            {
                copies.push(Choice::Message(text));
            }
        }
        choices.extend(copies);
        let rows = f32::from(viewport.size.height) / f32::from(window.rem_size());
        choices.truncate(KEYS.len().min(((rows - 4.) / 1.5) as usize));
        Hints {
            viewport,
            top: (top.item_ix, top.offset_in_item),
            choices,
        }
    }

    pub(super) fn hint_key(
        &mut self,
        key: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.genui.expanded().is_some() || self.live.link_menu.is_some() {
            return false;
        }
        let Some(browse) = &mut self.browse else {
            return false;
        };
        if key.key == "f" {
            browse.pending_g = false;
            if browse.hints.is_none() {
                self.live.glide = None;
                let hints = self.collect_hints(window, cx);
                if let Some(browse) = &mut self.browse {
                    browse.hints = Some(hints);
                }
                cx.notify();
            }
            return true;
        }
        let Some(hints) = browse.hints.take() else {
            return false;
        };
        cx.notify();
        let Some(ix) = KEYS.find(key.key.as_str()).filter(|_| key.key.len() == 1) else {
            return true;
        };
        if hints != self.collect_hints(window, cx) {
            return true;
        }
        match hints.choices.into_iter().nth(ix) {
            Some(Choice::Link(url)) => {
                if let Some(open) = links::open_link(&url, cx) {
                    cx.emit(open);
                }
            }
            Some(Choice::Message(text) | Choice::Code(text)) => self.copy_text(text, cx),
            None => {}
        }
        true
    }

    pub(super) fn render_hints(&self, cx: &App) -> Option<AnyElement> {
        let hints = self.browse.as_ref()?.hints.as_ref()?;
        let mut picker = v_flex()
            .debug_selector(|| "browse-hints".into())
            .absolute()
            .left(rems(1.))
            .right(rems(1.))
            .top(rems(0.5))
            .rounded_lg()
            .bg(ui::surface())
            .text_color(ui::fg())
            .text_sm()
            .p_2();
        if hints.choices.is_empty() {
            picker = picker.child(language::text(cx, "session.view.no_hints"));
        }
        for (key, choice) in KEYS.chars().zip(&hints.choices) {
            let (kind, text) = match choice {
                Choice::Link(url) => (language::text(cx, "session.view.open_link"), url),
                Choice::Code(code) => (language::text(cx, "session.view.copy_code"), code),
                Choice::Message(text) => (language::text(cx, "session.view.copy_message"), text),
            };
            picker = picker.child(
                h_flex()
                    .gap_2()
                    .h(rems(1.5))
                    .child(
                        div()
                            .flex_none()
                            .text_color(ui::accent())
                            .child(key.to_string()),
                    )
                    .child(div().flex_none().child(kind))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(gentle_core::text::first_line(text, 120)),
                    ),
            );
        }
        Some(picker.into_any_element())
    }
}
