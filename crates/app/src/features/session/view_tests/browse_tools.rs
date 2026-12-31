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
    cx.simulate_keystrokes("v y");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("the fix"));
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
