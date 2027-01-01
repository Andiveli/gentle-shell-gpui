//! One rendered-line step inside a Markdown text view in the transcript.

use gpui_kit::base::text::{CaretAffinity, RenderedText, TextViewState};
use gpui_kit::{Bounds, ListState, Pixels, px};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Direction {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Motion {
    Moved {
        offset: usize,
        x: Pixels,
        delta: Pixels,
    },
    Boundary,
    /// No reliable destination in this paint. Keep the head; if nonzero,
    /// scroll by delta before retrying against the same snapshot next frame.
    NeedsPaint {
        delta: Pixels,
    },
}

/// Invert the renderer's source map at one character, not by assuming that
/// Markdown delimiters, escapes and rendered bytes have identical lengths.
fn source_at(text: &RenderedText, offset: usize) -> Option<usize> {
    let source = text.source();
    let maps = |start: usize| {
        let ch = source.get(start..)?.chars().next()?;
        text.range_for_source(start..start + ch.len_utf8())
    };
    if maps(offset).is_some_and(|r| r.contains(&offset)) {
        return Some(offset);
    }
    let (mut lo, mut hi) = (0, source.len());
    while lo < hi {
        let mid = source.floor_char_boundary(lo + (hi - lo) / 2);
        let end = mid + source[mid..].chars().next()?.len_utf8();
        if text.range_for_source(0..end).is_some_and(|r| r.end > offset) {
            hi = mid;
        } else {
            lo = end;
        }
    }
    maps(lo)?.contains(&offset).then_some(lo)
}

impl Direction {
    fn beyond(self, current: Bounds<Pixels>, next: Bounds<Pixels>) -> bool {
        match self {
            Self::Down => next.center().y >= current.bottom(),
            Self::Up => next.center().y < current.top(),
        }
    }

    // Never sacrifice the target line to fit the context in a small pane.
    fn reveal(
        self,
        viewport: Bounds<Pixels>,
        target: Bounds<Pixels>,
        context: Bounds<Pixels>,
    ) -> Pixels {
        match self {
            Self::Down => (context.bottom() - viewport.bottom())
                .min(target.top() - viewport.top())
                .max(px(0.)),
            Self::Up => (context.top() - viewport.top())
                .max(target.bottom() - viewport.bottom())
                .min(px(0.)),
        }
    }
}

/// `offset` indexes rendered UTF-8, `preferred_x` is a window coordinate.
/// Keep the returned x for subsequent vertical steps, even on short lines.
/// The caller owns scrolling, selection highlights and the unchanged anchor.
pub(super) fn step(
    state: &TextViewState,
    list: &ListState,
    offset: usize,
    preferred_x: Option<Pixels>,
    direction: Direction,
) -> Motion {
    let text = state.rendered_text();
    let body = text.as_str();
    if state.is_parsing() || !body.is_char_boundary(offset) || offset >= body.len() {
        return Motion::NeedsPaint { delta: px(0.) };
    }
    // Query the leading caret of each displayed character: the downstream
    // side of a wrap is on the new line. Unlike a point hit, caret geometry
    // can reach the rest of a laid-out paragraph beyond the clipping mask.
    let caret = |source| state.bounds_for_source_offset(source, CaretAffinity::Downstream);
    // A horizontal motion can land on the synthetic space between cells.
    // Borrow the next cell's geometry without changing the copied range.
    let current_source = body[offset..]
        .char_indices()
        .find_map(|(i, c)| match source_at(&text, offset + i) {
            None if c == ' ' => None,
            source => Some(source),
        })
        .flatten();
    let Some(current) = current_source.and_then(caret) else {
        return Motion::NeedsPaint { delta: px(0.) };
    };
    let x = preferred_x.unwrap_or(current.left());
    let viewport = list.viewport_bounds();
    let mut prior = current;
    let mut best: Option<(usize, Bounds<Pixels>)> = None;
    let mut lines = 0;
    let mut before = body[..offset].char_indices().rev();
    let mut after = body[offset..].char_indices().skip(1);
    let adjacent = std::iter::from_fn(|| match direction {
        Direction::Down => after.next().map(|(i, c)| (offset + i, c)),
        Direction::Up => before.next(),
    });
    // Walk only as far as the destination and two context lines. A block
    // separator has no glyph and must not become an endpoint.
    for (i, c) in adjacent {
        if matches!(c, '\n' | '\r') {
            continue;
        }
        let source = source_at(&text, i);
        // Rendered table separators have no source glyph, even after a repaint.
        if c == ' ' && source.is_none() {
            continue;
        }
        let Some(bounds) = source.and_then(caret) else {
            // A separate virtualized block may not yet have a layout. Do
            // not invent its text position or advance to a later block.
            let extent = state.bounds();
            let delta = match direction {
                Direction::Down => (extent.bottom() - viewport.bottom())
                    .min(prior.size.height)
                    .max(px(0.)),
                Direction::Up => (extent.top() - viewport.top())
                    .max(-prior.size.height)
                    .min(px(0.)),
            };
            return Motion::NeedsPaint { delta };
        };
        if direction.beyond(prior, bounds) {
            lines += 1;
            prior = bounds;
            if lines == 3 {
                break;
            }
        }
        if lines == 1
            && best.is_none_or(|(_, b)| {
                f32::from(bounds.left() - x).abs() < f32::from(b.left() - x).abs()
            })
        {
            best = Some((i, bounds));
        }
    }
    let Some((offset, target)) = best else {
        return Motion::Boundary;
    };
    Motion::Moved {
        offset,
        x,
        delta: direction.reveal(viewport, target, prior),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::text::TextViewState;
    use gpui_kit::{
        AppContext as _, Entity, ListOffset, TestAppContext, VisualTestContext, px, size,
    };
    use serde_json::json;

    use super::super::SessionView;
    use super::{Direction::*, Motion, step};

    fn painted<'a>(
        source: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<SessionView>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut view = SessionView::new(std::env::temp_dir(), None, window, cx, false);
            view.backend.started = true;
            view.enable_test_composer(cx);
            view.transcript.load_messages(&[json!({
                "role": "assistant", "content": [{"type": "text", "text": source}]
            })]);
            view.sync_view(cx);
            view
        });
        cx.simulate_resize(size(px(640.), px(440.)));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.list.state().scroll_to(ListOffset {
                item_ix: 1,
                offset_in_item: px(0.),
            });
            cx.notify();
        });
        cx.run_until_parked();
        (view, cx)
    }

    #[gpui::test]
    fn an_unpainted_view_is_not_the_end_of_the_document(cx: &mut TestAppContext) {
        let (view, cx) = painted("visible", cx);
        let list = view.read_with(cx, |view, _| view.list.state());
        let waiting = cx.update(|_, cx| {
            cx.new(|cx| TextViewState::markdown("first\n\nsecond", cx).hit_testable(true))
        });
        waiting.read_with(cx, |state, _| {
            assert_eq!(
                step(state, &list, 0, None, Down),
                Motion::NeedsPaint { delta: px(0.) }
            );
        });
    }

    const TABLE: &str = "| Key | Name |\n| --- | --- |\n| A | Red |\n| B | Blue |\n\nFirst\n\nSecond";

    #[gpui::test]
    fn up_below_a_table_reaches_the_previous_line_without_scrolling(cx: &mut TestAppContext) {
        let (view, cx) = painted(TABLE, cx);
        view.read_with(cx, |view, cx| {
            let state = view.markdown[&(0, 0)].0.read(cx);
            let text = state.rendered_text();
            let start = text.as_str().find("Second").unwrap();
            let first = text.as_str().find("First").unwrap();
            let moved = step(state, &view.list.state(), start, None, Up);
            let Motion::Moved { offset, delta, .. } = moved else {
                panic!("expected first line below table, got {moved:?}");
            };
            assert_eq!((offset, delta), (first, px(0.)));
        });
    }

    #[gpui::test]
    fn vertical_table_motion_preserves_the_column_in_both_directions(cx: &mut TestAppContext) {
        let (view, cx) = painted(TABLE, cx);
        view.read_with(cx, |view, cx| {
            let state = view.markdown[&(0, 0)].0.read(cx);
            let text = state.rendered_text();
            let red = text.as_str().find("Red").unwrap();
            let blue = text.as_str().find("Blue").unwrap();
            for (from, dir, to) in [(red, Down, blue), (blue, Up, red)] {
                let moved = step(state, &view.list.state(), from, None, dir);
                let Motion::Moved { offset, delta, .. } = moved else {
                    panic!("expected adjacent table row, got {moved:?}");
                };
                assert_eq!((offset, delta), (to, px(0.)));
            }
        });
    }

    #[gpui::test]
    fn short_line_clamps_the_head_not_the_preferred_column(cx: &mut TestAppContext) {
        let (view, cx) = painted("**éab**\\\nx\\\n**éab**", cx);
        view.read_with(cx, |view, cx| {
            let list = view.list.state();
            let state = view.markdown[&(0, 0)].0.read(cx);
            let text = state.rendered_text();
            let start = text.as_str().find('b').unwrap();
            let short = text.as_str().find('x').unwrap();
            let end = text.as_str().rfind('b').unwrap();
            let Motion::Moved { offset, x, delta } = step(state, &list, start, None, Down) else {
                panic!("the next line is painted");
            };
            assert_eq!((offset, delta), (short, px(0.)));
            for (from, dir, to) in [(short, Down, end), (end, Up, short), (short, Up, start)] {
                assert_eq!(
                    step(state, &list, from, Some(x), dir),
                    Motion::Moved {
                        offset: to,
                        x,
                        delta: px(0.)
                    }
                );
            }
            assert_eq!(step(state, &list, start, None, Up), Motion::Boundary);
            assert_eq!(step(state, &list, end, None, Down), Motion::Boundary);
        });
    }

    #[gpui::test]
    fn soft_wrap_uses_the_downstream_caret_of_the_first_word(cx: &mut TestAppContext) {
        use gpui_kit::base::text::CaretAffinity::Downstream;

        let source = "word ".repeat(160);
        let (view, cx) = painted(&source, cx);
        view.read_with(cx, |view, cx| {
            let list = view.list.state();
            let state = view.markdown[&(0, 0)].0.read(cx);
            let caret = |at| state.bounds_for_source_offset(at, Downstream).unwrap();
            let first = caret(0);
            let wrap = (5..source.len())
                .step_by(5)
                .find(|&i| caret(i).top() > first.top())
                .unwrap();
            for (from, dir, to) in [(0, Down, wrap), (wrap, Up, 0)] {
                assert_eq!(
                    step(state, &list, from, Some(first.left()), dir),
                    Motion::Moved {
                        offset: to,
                        x: first.left(),
                        delta: px(0.)
                    }
                );
            }
        });
    }

    #[gpui::test]
    fn directional_context_stops_at_both_text_edges(cx: &mut TestAppContext) {
        let source = ["a"; 40].join("\\\n");
        let (view, cx) = painted(&source, cx);
        let list = view.read_with(cx, |view, _| view.list.state());
        let viewport = list.viewport_bounds();
        let answer = cx.debug_bounds("answer-0-0").unwrap();
        assert!(answer.size.height > viewport.size.height);
        let height = f32::from(answer.size.height) / 40.;
        let mut head = 0;
        for dir in [Down, Up] {
            let mut scrolled = false;
            for n in 1..40usize {
                let (line, context) = match dir {
                    Down => (n, (n + 2).min(39)),
                    Up => (39 - n, (39 - n).saturating_sub(2)),
                };
                let top = cx.debug_bounds("answer-0-0").unwrap().top();
                let y = top + px(context as f32 * height);
                let expected = match dir {
                    Down => (y + px(height) - viewport.bottom()).max(px(0.)),
                    Up => (y - viewport.top()).min(px(0.)),
                };
                let motion = view.read_with(cx, |view, cx| {
                    step(view.markdown[&(0, 0)].0.read(cx), &list, head, None, dir)
                });
                let Motion::Moved { offset, delta, .. } = motion else {
                    panic!("missing line {line}: {motion:?}");
                };
                assert_eq!(offset, 2 * line, "one letter plus a hard break per line");
                assert!(
                    f32::from(delta - expected).abs() <= 1.,
                    "{motion:?} vs {expected:?}"
                );
                head = offset;
                if delta != px(0.) {
                    scrolled = true;
                    list.scroll_by(delta);
                    view.update(cx, |_, cx| cx.notify());
                    cx.run_until_parked();
                }
            }
            assert!(scrolled);
            view.read_with(cx, |view, cx| {
                assert_eq!(
                    step(view.markdown[&(0, 0)].0.read(cx), &list, head, None, dir),
                    Motion::Boundary
                );
            });
        }
    }
}
