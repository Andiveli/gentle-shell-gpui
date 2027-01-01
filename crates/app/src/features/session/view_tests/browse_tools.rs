use super::*;

fn reader<'a>(
    cx: &'a mut TestAppContext,
    messages: &[Value],
) -> (Entity<SessionView>, &'a mut VisualTestContext) {
    let (view, cx) = rooted_tab(cx);
    view.update_in(cx, |view, window, cx| {
        view.enable_test_composer(cx);
        view.transcript.load_messages(messages);
        view.sync_view(cx);
        view.focus_composer(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-v");
    (view, cx)
}

#[gpui::test]
fn search_reveals_an_offscreen_message(cx: &mut TestAppContext) {
    let mut messages = vec![json!({"role": "user", "content": "ordinary"}); 100];
    messages[12] = json!({"role": "user", "content": "needle"});
    let (view, cx) = reader(cx, &messages);
    let state = view.read_with(cx, |view, _| view.list.state());
    let visible = || {
        let viewport = state.viewport_bounds();
        state
            .bounds_for_item(13)
            .is_some_and(|row| row.bottom() > viewport.top() && row.top() < viewport.bottom())
    };
    assert!(!visible());
    cx.simulate_keystrokes("/ n e e d l e enter");
    cx.run_until_parked();
    assert!(visible(), "search must reveal the matched message");
}

#[gpui::test]
fn visual_yank_copies_the_selected_reply(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": "the fix"}]});
    let (_view, cx) = reader(cx, &[reply]);
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes("v v l l l l l l y");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("the fix"));
}

fn assert_yank(cx: &mut VisualTestContext, keys: &str, expected: &str) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes(keys);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(expected), "{keys}");
    assert!(drawn(cx, "browse-mode"), "y must keep browsing");
}

#[gpui::test]
fn visual_yank_includes_the_cursor_and_keeps_the_cursor(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": "the fix"}]});
    let (view, cx) = reader(cx, &[reply]);
    assert_yank(cx, "v v l l y", "the");
    assert_yank(cx, "space l y", "e ");
    press_escape(cx);
    assert!(drawn(cx, "browse-mode"));
    press_escape(cx);
    assert!(!drawn(cx, "browse-mode"));
    cx.simulate_input("draft");
    assert_eq!(composer_text(&view, cx), "draft");
}

#[gpui::test]
fn visual_starts_on_visible_text_not_the_offscreen_start_of_a_reply(cx: &mut TestAppContext) {
    let text = format!("Hidden introduction.\n\n{}", "xxxx\n\n".repeat(100));
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": text}]});
    let (view, cx) = reader(cx, &[reply]);
    let answer = bounds(cx, "answer-0-0");
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    assert!(answer.top() + px(48.) < viewport.top());
    assert_yank(cx, "v v y", "x");
}

#[gpui::test]
fn visual_h_shrinks_a_selection_by_one_rendered_character(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": "**é猫** [🦀](https://example.com/guide)!"
    }]});
    let (_view, cx) = reader(cx, &[reply]);
    // Cross both Markdown boundaries, then step back from the exclamation mark.
    assert_yank(cx, "v v l l l l h y", "é猫 🦀");
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn visual_word_motions_keep_the_original_anchor(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": "the fix now"}]});
    let (_view, cx) = reader(cx, &[reply]);
    // Jump to 'now', back to 'fix', then to its final character.
    assert_yank(cx, "v v w w b e y", "the fix");
}

/// One tall paragraph with explicit Markdown hard breaks. The first and
/// third lines have identical glyphs so the desired column is unambiguous.
fn multiline_reader(cx: &mut TestAppContext) -> (Entity<SessionView>, &mut VisualTestContext) {
    let text = format!("alpha\\\nx\\\nalpha{}", "\\\nalpha".repeat(37));
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": text}]});
    let (view, cx) = reader(cx, &[reply]);
    cx.simulate_resize(gpui_kit::size(px(880.), px(440.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("home");
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    let answer = bounds(cx, "answer-0-0");
    assert!(answer.top() >= viewport.top() && answer.bottom() > viewport.bottom());
    (view, cx)
}

#[gpui::test]
fn visual_j_k_move_the_endpoint_but_browse_j_k_scroll(cx: &mut TestAppContext) {
    let (view, cx) = multiline_reader(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    let position = || {
        let top = state.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    };
    let start = position();
    cx.simulate_keystrokes("v v j");
    assert_eq!(position(), start, "the second line is already visible");
    cx.simulate_keystrokes("k");
    assert_eq!(position(), start);
    assert_yank(cx, "y", "a");
    press_escape(cx);
    cx.simulate_keystrokes("j");
    let down = position();
    assert!(down > start, "normal browse scrolling resumes after Escape");
    cx.simulate_keystrokes("k");
    assert!(position() < down);
}

#[gpui::test]
fn visual_j_keeps_the_anchor_and_column_across_a_short_line(cx: &mut TestAppContext) {
    let (_view, cx) = multiline_reader(cx);
    let before = bounds(cx, "answer-0-0");
    assert_yank(cx, "v v l l j j y", "alpha\nx\nalp");
    assert_eq!(bounds(cx, "answer-0-0"), before);
}

#[gpui::test]
fn visual_j_follows_a_soft_wrap_without_inserting_a_newline(cx: &mut TestAppContext) {
    use gpui_kit::base::text::CaretAffinity;

    let text = "word ".repeat(400);
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": text}]});
    let (view, cx) = reader(cx, &[reply]);
    cx.simulate_keystrokes("home");
    let answer = bounds(cx, "answer-0-0");
    // Measure the wrap from the painted TextView rather than guessing a
    // character count that depends on the platform font and reading width.
    let second = view.read_with(cx, |view, cx| {
        let state = view.markdown[&(0, 0)].0.read(cx);
        let caret = |i| state.bounds_for_source_offset(i, CaretAffinity::Downstream);
        let first = caret(0).expect("first word is visible");
        (5..text.len())
            .step_by(5)
            .find(|&i| caret(i).is_some_and(|b| b.top() > first.top()))
            .expect("the paragraph wraps within the viewport")
    });
    assert_yank(cx, "v v j y", &text[..=second]);
    assert_eq!(bounds(cx, "answer-0-0"), answer);
}

#[gpui::test]
fn visual_j_k_keep_two_lines_of_context_until_the_document_edges(cx: &mut TestAppContext) {
    let (view, cx) = multiline_reader(cx);
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    let answer = bounds(cx, "answer-0-0");
    let line = f32::from(answer.size.height) / 40.;
    let mut top = answer.top();
    cx.simulate_keystrokes("v v k");
    assert_eq!(bounds(cx, "answer-0-0").top(), top);
    for (key, lines) in [("j", 1..40), ("k", 0..39)] {
        let start = top;
        for index in lines {
            let target: usize = if key == "j" { index } else { 38 - index };
            // With six lines visible, moving from line 4 to 5 reveals line 7.
            // Once the last line is visible, move the cursor without scrolling.
            let context: usize = if key == "j" {
                (target + 2).min(39)
            } else {
                target.saturating_sub(2)
            };
            let y = top + px(line * context as f32);
            let overflow = if key == "j" {
                (y + px(line) - viewport.bottom()).max(px(0.))
            } else {
                (viewport.top() - y).max(px(0.))
            };
            cx.simulate_keystrokes(key);
            let next = bounds(cx, "answer-0-0").top();
            let moved = if key == "j" { top - next } else { next - top };
            assert!(
                (f32::from(moved - overflow)).abs() <= 1.,
                "{key} to line {target}: moved {moved:?}, overflow {overflow:?}"
            );
            top = next;
        }
        assert_ne!(top, start, "{key} must eventually reveal more text");
        cx.simulate_keystrokes(key);
        assert_eq!(bounds(cx, "answer-0-0").top(), top, "stop at the edge");
    }
    assert_yank(cx, "y", "a");
}

#[gpui::test]
fn escape_cancels_visual_without_copying_or_leaving_browse(cx: &mut TestAppContext) {
    let (view, cx) = super::browse::draft_pane(cx);
    let draft = composer_text(&view, cx);
    let images = image_keys(&view, cx);
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes("alt-v home v v l l");
    press_escape(cx);
    assert!(drawn(cx, "browse-mode"));
    cx.simulate_keystrokes("y");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("before"));
    assert_eq!(composer_text(&view, cx), draft);
    assert_eq!(image_keys(&view, cx), images);
}

#[gpui::test]
fn visual_moves_before_anchoring_and_escape_keeps_the_head(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": "the fix now"}]});
    let (_view, cx) = reader(cx, &[reply]);
    assert_yank(cx, "v w y", "before");
    cx.simulate_keystrokes("space l");
    press_escape(cx);
    assert_yank(cx, "y", "before");
    assert_yank(cx, "v l y", "ix");
    assert_yank(cx, "h space l y", "ix");
}

#[gpui::test]
fn search_steps_between_individual_matches_in_one_reply(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": "intro hitA hitB hitC"
    }]});
    let (view, cx) = reader(cx, &[reply]);
    // The suffix distinguishes occurrences. Starting a selection on the
    // message, or preselecting the entire match, gives a different range.
    assert_yank(cx, "/ h i t enter v v l l l y", "hitA");
    press_escape(cx);
    assert_yank(cx, "n v v l l l y", "hitB");
    press_escape(cx);
    assert_yank(cx, "shift-n v v l l l y", "hitA");
    assert_eq!(composer_text(&view, cx), "");
}

#[gpui::test]
fn hint_copy_requires_a_choice_and_escape_keeps_browsing(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": "the fix"}]});
    let (_view, cx) = reader(cx, &[reply]);
    let copied = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes("f");
    assert!(drawn(cx, "browse-hints"));
    assert_eq!(copied(cx).as_deref(), Some("before"));
    cx.simulate_keystrokes("escape a");
    assert!(!drawn(cx, "browse-hints"));
    assert!(drawn(cx, "browse-mode"));
    assert_eq!(copied(cx).as_deref(), Some("before"));
    cx.simulate_keystrokes("f a");
    assert_eq!(copied(cx).as_deref(), Some("the fix"));
}

#[gpui::test]
fn code_hint_copies_the_block_not_a_link_inside_it(cx: &mut TestAppContext) {
    let code = "[Guide](https://example.com/guide)";
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": format!("```md\n{code}\n```")
    }]});
    let (_view, cx) = reader(cx, &[reply]);
    cx.simulate_keystrokes("f a");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(code));
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn hints_skip_folded_tool_notes(cx: &mut TestAppContext) {
    let messages = [
        json!({"role": "assistant", "content": [
            {"type": "text", "text": "[Guide](https://example.com)"},
            {"type": "toolCall", "id": "a", "name": "read", "arguments": {"path": "a"}}
        ]}),
        json!({"role": "toolResult", "toolCallId": "a", "toolName": "read",
            "content": [{"type": "text", "text": "ok"}], "isError": false}),
    ];
    let (_view, cx) = reader(cx, &messages);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    cx.simulate_keystrokes("f a");
    assert_eq!(cx.opened_url(), None);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("before"));
}

#[gpui::test]
fn hints_include_formatted_link_labels(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": "[**Guide**](https://example.com/guide)"
    }]});
    let (_view, cx) = reader(cx, &[reply]);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.simulate_keystrokes("f a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/guide"));
}

#[gpui::test]
fn link_hint_opens_only_the_chosen_destination(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": "[Guide](https://example.com/guide)"
    }]});
    let (_view, cx) = reader(cx, &[reply]);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.simulate_keystrokes("f");
    assert_eq!(cx.opened_url(), None);
    cx.simulate_keystrokes("a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/guide"));
}

#[gpui::test]
fn hints_reach_the_visible_link_in_a_tall_segmented_answer(cx: &mut TestAppContext) {
    let text = format!(
        "[Guide](https://example.com/guide)\n\n```rust\nlet x = 1;\n```\n\n{}",
        "More explanation.\n\n".repeat(100)
    );
    let reply = json!({"role": "assistant", "content": [{"type": "text", "text": text}]});
    let (view, cx) = reader(cx, &[reply]);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    let answer = cx.debug_bounds("answer-0-0").expect("answer is drawn");
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    assert!(answer.top() >= viewport.top() && answer.top() < viewport.bottom());
    assert!(answer.bottom() > viewport.bottom());
    cx.simulate_keystrokes("f");
    assert_eq!(cx.opened_url(), None);
    cx.simulate_keystrokes("a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/guide"));
}

#[gpui::test]
fn hints_place_the_letter_over_the_link_in_a_short_answer(cx: &mut TestAppContext) {
    let reply = json!({"role": "assistant", "content": [{
        "type": "text", "text": "[Guide](https://example.com/guide)"
    }]});
    let (_view, cx) = reader(cx, &[reply]);
    assert!(!drawn(cx, "browse-hint-a"));
    let answer = cx.debug_bounds("answer-0-0").expect("answer is drawn");
    cx.simulate_keystrokes("f");
    cx.run_until_parked();
    let badge = cx.debug_bounds("browse-hint-a").expect("link has a badge");
    // The only link starts at the left edge of this single-line answer.
    assert!(badge.bottom() > answer.top() && badge.top() < answer.bottom());
    assert!(badge.right() > answer.left() && badge.left() < answer.left() + px(48.));
    cx.simulate_keystrokes("escape");
    assert!(!drawn(cx, "browse-hint-a"));
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn f_again_cancels_the_badges_without_activating_or_leaving_browse(cx: &mut TestAppContext) {
    let (view, cx) = super::browse::draft_pane(cx);
    let draft = composer_text(&view, cx);
    let images = image_keys(&view, cx);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("unchanged".into()));
    cx.simulate_keystrokes("alt-v home f");
    assert!(drawn(cx, "browse-hint-a"));
    assert!(drawn(cx, "browse-hint-b"));
    // Holding f is not a second deliberate press.
    cx.simulate_keystrokes("f");
    assert!(drawn(cx, "browse-hints"));
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("f").unwrap(),
    });
    cx.simulate_keystrokes("f");
    assert!(!drawn(cx, "browse-hints"));
    assert!(!drawn(cx, "browse-hint-a"));
    assert!(!drawn(cx, "browse-hint-b"));
    assert!(drawn(cx, "browse-chat-frame"));
    // Neither of the old labels should still be armed.
    cx.simulate_keystrokes("a b");
    assert_eq!(cx.opened_url(), None);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("unchanged"));
    assert_eq!(composer_text(&view, cx), draft);
    assert_eq!(image_keys(&view, cx), images);
}

#[gpui::test]
fn hints_paint_over_the_link_and_copy_button_with_a_multiline_draft(cx: &mut TestAppContext) {
    let (view, cx) = super::browse::draft_pane(cx);
    let draft = composer_text(&view, cx);
    let images = image_keys(&view, cx);
    cx.update(|_, cx| {
        crate::features::browser::external::set_test_agent_pages(
            gentle_core::web_browsers::AgentPages::Browser,
            cx,
        );
    });
    cx.simulate_keystrokes("alt-v home");
    let answer = bounds(cx, "answer-0-0");
    let copy = bounds(cx, "copy-code");
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    assert!(answer.bottom() > viewport.bottom());
    assert!(viewport.contains(&copy.center()));

    // A selector alone can survive a clipped overlay. Check that the scene
    // also gained the two contrasting badge backgrounds, not just layout.
    let backings = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            let fill: gpui_kit::Background = crate::shared::ui::fg().into();
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.background == fill)
                .count()
        })
    };
    let before = backings(cx);
    cx.simulate_keystrokes("f");
    let link_badge = bounds(cx, "browse-hint-a");
    let copy_badge = bounds(cx, "browse-hint-b");
    for badge in [link_badge, copy_badge] {
        assert!(badge.size.width > px(0.) && badge.size.height > px(0.));
        assert!(badge.top() >= viewport.top() && badge.bottom() <= viewport.bottom());
        assert!(badge.left() >= viewport.left() && badge.right() <= viewport.right());
    }
    // Guide is the first word of the first line, above the fenced block.
    assert!(link_badge.center().x >= answer.left());
    assert!(link_badge.center().x < answer.left() + px(48.));
    assert!(link_badge.center().y >= answer.top());
    assert!(link_badge.center().y < answer.top() + px(24.));
    assert!(copy.contains(&copy_badge.center()));
    assert!(backings(cx) >= before + 2, "both badges must be painted");
    assert_eq!(cx.opened_url(), None);
    cx.simulate_keystrokes("b");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("let x = 1;"));
    assert_eq!(cx.opened_url(), None);
    cx.simulate_keystrokes("f a");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/guide"));
    cx.simulate_keystrokes("escape");
    assert!(!drawn(cx, "browse-mode"));
    assert_eq!(composer_text(&view, cx), draft);
    assert_eq!(image_keys(&view, cx), images);
}
