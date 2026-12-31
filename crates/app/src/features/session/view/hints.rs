//! Keyboard choices for the painted conversation. Never derive a URL from
//! a substring (in particular, text in a code block is not a link).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gentle_core::markdown::{MarkdownPlan, SegmentKind};
use gpui_kit::base::text::{
    CaretAffinity, MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    editor_host::parse_markdown,
    markdown_ast::Node,
};
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;

use super::{Block, Browse, GroupRow, Item, SessionView, assistant_visible, language, links, ui};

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
    origin: Point<Pixels>,
    choices: Vec<(Point<Pixels>, Choice)>,
}

type SegmentKey = (usize, usize, usize);

#[derive(Default)]
pub(in crate::features::session) struct HintLayout {
    segments: RefCell<HashMap<SegmentKey, Entity<TextViewState>>>,
    origin: Rc<Cell<Point<Pixels>>>,
    pub(super) buttons: Buttons,
}

impl HintLayout {
    pub(super) fn invalidate(&mut self, from: usize) {
        self.segments.get_mut().retain(|key, _| key.0 < from);
        self.buttons = Buttons::default();
    }

    // TextView::markdown owns an anonymous state. Keep the actual state we
    // paint so an offset is always local to the correct segment.
    pub(super) fn segment(
        &self,
        key: SegmentKey,
        source: &str,
        cx: &mut Context<SessionView>,
    ) -> Entity<TextViewState> {
        let mut segments = self.segments.borrow_mut();
        let state = segments
            .entry(key)
            .or_insert_with(|| cx.new(|cx| TextViewState::markdown(source, cx).hit_testable(true)));
        if !state.read(cx).is_parsing() && state.read(cx).rendered_text().source() != source {
            state.update(cx, |state, cx| state.set_text(source, cx));
        }
        state.clone()
    }

    pub(super) fn forget(&mut self, key: SegmentKey) {
        self.segments.get_mut().remove(&key);
    }

    // The list can have a left gutter. Its origin isn't the overlay's.
    pub(super) fn measure_overlay(&self) -> impl IntoElement + use<> {
        let origin = self.origin.clone();
        canvas(
            move |bounds, _, _| origin.set(bounds.origin),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[derive(Clone)]
pub(super) enum CopyTarget {
    Message,
    Code(SharedString),
    Folded,
}

struct Button {
    ix: usize,
    bounds: Bounds<Pixels>,
    target: CopyTarget,
}

// A fresh sink per render. TextView's code action callback requires Send + Sync.
#[derive(Clone, Default)]
pub(super) struct Buttons(Arc<Mutex<Vec<Button>>>);

impl Buttons {
    pub(super) fn track(&self, row: Div, ix: usize, target: CopyTarget) -> Div {
        let buttons = self.0.clone();
        row.on_children_prepainted(move |children, _, _| {
            // Both code headers put Copy last. The message bar has just Copy.
            if let Some(&bounds) = children.last()
                && let Ok(mut buttons) = buttons.lock()
            {
                buttons.push(Button {
                    ix,
                    bounds,
                    target: target.clone(),
                });
            }
        })
    }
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

impl Links {
    fn painted(
        state: &TextViewState,
        source: &str,
        viewport: Bounds<Pixels>,
        choices: &mut Vec<(Point<Pixels>, Choice)>,
    ) {
        if state.is_parsing() || state.rendered_text().source() != source {
            return;
        }
        let found = Self::default();
        let extensions = MarkdownExtensions::default().plugin(found.clone());
        if parse_markdown(source, Arc::new(extensions)).is_err() {
            return;
        }
        if let Ok(links) = found.0.lock() {
            for (offset, url) in links.iter() {
                // A caret has zero width, so a rectangle intersection would
                // discard even the links directly under the reader's eyes.
                if let Some(b) = state.bounds_for_source_offset(*offset, CaretAffinity::Downstream)
                    && b.left() >= viewport.left()
                    && b.left() < viewport.right()
                    && b.top() >= viewport.top()
                    && b.bottom() <= viewport.bottom()
                {
                    choices.push((b.origin, Choice::Link(url.clone())));
                }
            }
        }
    }
}

impl SessionView {
    fn collect_hints(&self, cx: &App) -> Hints {
        let state = self.list.state();
        let viewport = state.viewport_bounds();
        let top = state.logical_scroll_top();
        let mut choices = Vec::new();
        let mut copies = Vec::new();
        let plans = self.segment_plans.borrow();
        let segments = self.hint_layout.segments.borrow();
        let buttons = self.hint_layout.buttons.0.lock().ok();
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
            let mut copyable = true;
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
                    if super::has_mermaid(text) {
                        copyable = false;
                        continue;
                    }
                    if let Some((_, MarkdownPlan::Segmented(parts))) = plans.get(&key)
                        && parts.iter().any(|s| s.kind == SegmentKind::Code)
                    {
                        for part in parts {
                            let key = (ix, block_ix, part.range.start);
                            if part.kind != SegmentKind::Code
                                && let Some(segment) = segments.get(&key)
                                && let Some(source) = text.get(part.range.clone())
                            {
                                Links::painted(segment.read(cx), source, viewport, &mut choices);
                            }
                        }
                    } else {
                        Links::painted(entity.read(cx), text, viewport, &mut choices);
                    }
                }
            }
            if let Some(buttons) = &buttons {
                let buttons = buttons.iter().filter(|b| b.ix == ix);
                // A preview's copy payload contains lines that weren't drawn.
                copyable &= !buttons.clone().any(|b| matches!(b.target, CopyTarget::Folded));
                for button in buttons {
                    let b = button.bounds;
                    // XSmall Copy is 22px in a 20px bar. Its edges can
                    // overhang the row even when the button is fully visible.
                    // Check ownership at its center, clipping at the viewport.
                    if b.size.width <= px(0.)
                        || b.size.height <= px(0.)
                        || b.top() < viewport.top()
                        || b.bottom() > viewport.bottom()
                        || b.left() < viewport.left()
                        || b.right() > viewport.right()
                        || b.center().y < row.top()
                        || b.center().y >= row.bottom()
                    {
                        continue;
                    }
                    let choice = match &button.target {
                        CopyTarget::Code(code) => Choice::Code(code.to_string()),
                        CopyTarget::Message if copyable => {
                            let Some(text) = self.message_text(ix).filter(|s| !s.is_empty()) else {
                                continue;
                            };
                            Choice::Message(text)
                        }
                        _ => continue,
                    };
                    copies.push((b.origin, choice));
                }
            }
        }
        copies.dedup();
        choices.extend(copies);
        choices.truncate(KEYS.len());
        Hints {
            viewport,
            top: (top.item_ix, top.offset_in_item),
            origin: self.hint_layout.origin.get(),
            choices,
        }
    }

    pub(super) fn hint_key(
        &mut self,
        key: &Keystroke,
        _window: &Window,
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
            if std::mem::replace(&mut browse.hint_key_down, true) {
                return true;
            }
            if !browse.cancel_hints() {
                self.live.glide = None;
                let hints = self.collect_hints(cx);
                if let Some(browse) = &mut self.browse {
                    browse.hints = Some(hints);
                }
            }
            cx.notify();
            return true;
        }
        let Some(hints) = browse.hints.take() else {
            return false;
        };
        cx.notify();
        let Some(ix) = KEYS.find(key.key.as_str()).filter(|_| key.key.len() == 1) else {
            return true;
        };
        if hints != self.collect_hints(cx) {
            return true;
        }
        match hints.choices.into_iter().nth(ix).map(|(_, action)| action) {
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
        let mut overlay = div()
            .debug_selector(|| "browse-hints".into())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden();
        if hints.choices.is_empty() {
            overlay = overlay.child(
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .rounded_md()
                    .bg(ui::surface())
                    .text_color(ui::fg())
                    .px_2()
                    .child(language::text(cx, "session.view.no_hints")),
            );
        }
        for (key, (position, _)) in KEYS.chars().zip(&hints.choices) {
            overlay = overlay.child(
                div()
                    .debug_selector(move || format!("browse-hint-{key}"))
                    .absolute()
                    .left(position.x - hints.origin.x)
                    .top(position.y - hints.origin.y)
                    .rounded_sm()
                    .bg(ui::fg())
                    .text_color(ui::surface())
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .px_1()
                    .child(key.to_string()),
            );
        }
        Some(overlay.into_any_element())
    }
}
