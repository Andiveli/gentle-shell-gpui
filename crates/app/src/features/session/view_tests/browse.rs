use super::*;
use pi_rpc::Incoming;

fn conversation(cx: &mut TestAppContext) -> (Entity<SessionView>, &mut VisualTestContext) {
    let (view, cx) = rooted_tab(cx);
    let messages = (0..100)
        .map(|n| json!({"role": "user", "content": format!("message {n}")}))
        .collect::<Vec<_>>();
    view.update_in(cx, |view, window, cx| {
        view.enable_test_composer(cx);
        view.transcript.load_messages(&messages);
        view.sync_view(cx);
        view.focus_composer(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_input("draft");
    (view, cx)
}

#[gpui::test]
fn alt_v_browses_the_transcript_while_the_reply_streams(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    // A step can stay within a tall row or cross into another virtual row.
    let position = || {
        let top = state.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    };
    cx.simulate_keystrokes("alt-v");
    let start = position();
    cx.simulate_keystrokes("k");
    let earlier = position();
    assert!(earlier < start, "k must scroll toward older messages");

    view.update_in(cx, |view, window, cx| {
        let events = [
            json!({"type": "message_start", "message": {"role": "assistant", "content": []}}),
            json!({"type": "message_update", "assistantMessageEvent": {
                "type": "text_start", "contentIndex": 0
            }}),
            json!({"type": "message_update", "assistantMessageEvent": {
                "type": "text_delta", "contentIndex": 0, "delta": "new output\n\n".repeat(300)
            }}),
        ];
        view.handle_batch(events.into_iter().map(Incoming::Event), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(position(), earlier, "output must not pull the reader down");
    cx.simulate_keystrokes("j");
    assert!(position() > earlier, "j must scroll toward newer messages");

    // Let the virtual list lay out the live text at the tail before paging.
    // No message_end: a finished reply must not satisfy this regression.
    cx.simulate_keystrokes("shift-g");
    cx.run_until_parked();
    assert!(state.is_following_tail());
    let live = cx.debug_bounds("browse-live-reply").expect("live reply");
    assert!(live.size.height > state.viewport_bounds().size.height * 2.);
    cx.simulate_keystrokes("pageup");
    cx.run_until_parked();
    let middle = position();
    assert_eq!(middle.0, 101, "the streaming reply follows 100 prompts");
    assert!(middle.1 > px(0.));
    cx.simulate_keystrokes("g g");
    assert_eq!(position(), (middle.0, px(0.)));
}

#[gpui::test]
fn escape_from_browse_returns_typing_to_the_untouched_draft(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let composer = view.read_with(cx, |view, _| view.composer());
    let draft = |cx: &mut VisualTestContext| composer.read_with(cx, |c, _| c.value().to_string());

    cx.simulate_keystrokes("j k");
    assert_eq!(draft(cx), "draftjk");
    cx.simulate_keystrokes("alt-v k j");
    assert_eq!(draft(cx), "draftjk", "browse keys must not edit the draft");
    cx.simulate_keystrokes("escape k j");
    assert_eq!(draft(cx), "draftjkkj");
}

#[gpui::test]
fn browse_jumps_pages_and_returns_to_insert(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    cx.simulate_keystrokes("alt-v g g");
    assert!(drawn(cx, "browse-mode"));
    assert!(state.logical_scroll_top().item_ix <= 1);
    cx.simulate_keystrokes("pagedown");
    let page = state.logical_scroll_top().item_ix;
    assert!(page > 1);
    cx.simulate_keystrokes("pageup");
    assert!(state.logical_scroll_top().item_ix < page);
    cx.simulate_keystrokes("shift-g");
    assert!(state.is_following_tail());
    cx.simulate_keystrokes("i j");
    assert!(!drawn(cx, "browse-mode"));
    let composer = view.read_with(cx, |view, _| view.composer());
    assert_eq!(composer.read_with(cx, |c, _| c.value().to_string()), "draftj");
}

#[gpui::test]
fn gg_rewinds_the_current_reply_then_skips_the_prompt(cx: &mut TestAppContext) {
    let (view, cx) = rooted_tab(cx);
    let messages = [
        json!({"role": "user", "content": "first question"}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "first answer"}]}),
        json!({"role": "user", "content": "second question"}),
        json!({"role": "assistant", "content": [{
            "type": "text", "text": "Another paragraph.\n\n".repeat(100)
        }]}),
    ];
    let state = view.update_in(cx, |view, window, cx| {
        view.enable_test_composer(cx);
        view.transcript.load_messages(&messages);
        view.sync_view(cx);
        view.focus_composer(window, cx);
        view.list.state()
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-v pageup");
    // Row zero is the list header. A page up from the tail is still well
    // inside the second answer, with more text both above and below it.
    let middle = state.logical_scroll_top();
    assert_eq!(middle.item_ix, 4);
    assert!(middle.offset_in_item > px(0.));
    assert!(!state.is_following_tail());
    for reply in [4, 2] {
        cx.simulate_keystrokes("g g");
        let top = state.logical_scroll_top();
        assert_eq!(top.item_ix, reply);
        assert_eq!(top.offset_in_item, px(0.));
    }
    cx.simulate_keystrokes("shift-g");
    assert!(state.is_following_tail());
}

#[gpui::test]
fn ctrl_home_reaches_the_first_prompt_and_g_returns_to_the_tail(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    cx.simulate_keystrokes("alt-v k");
    assert!(state.logical_scroll_top().item_ix > 1);
    cx.simulate_keystrokes("ctrl-home");
    let top = state.logical_scroll_top();
    assert!(top.item_ix <= 1);
    assert_eq!(top.offset_in_item, px(0.));
    cx.simulate_keystrokes("shift-g");
    assert!(state.is_following_tail());
}

#[gpui::test]
fn browse_frame_does_not_move_the_transcript(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    assert!(!drawn(cx, "browse-chat-frame"));
    let viewport = state.viewport_bounds();
    let top = state.logical_scroll_top();
    for (key, visible) in [("alt-v", true), ("escape", false)] {
        cx.simulate_keystrokes(key);
        assert_eq!(drawn(cx, "browse-chat-frame"), visible);
        assert_eq!(state.viewport_bounds(), viewport);
        let after = state.logical_scroll_top();
        assert_eq!(after.item_ix, top.item_ix);
        assert_eq!(after.offset_in_item, top.offset_in_item);
    }
}

/// A reading column with a task header and an unsent draft taking up part
/// of the pane. Use the existing in-memory image fixture, never a file.
pub(super) fn draft_pane(cx: &mut TestAppContext) -> (Entity<SessionView>, &mut VisualTestContext) {
    let (view, cx) = rooted_tab(cx);
    cx.simulate_resize(gpui_kit::size(px(1080.), px(760.)));
    cx.update(|_, cx| {
        super::super::todo_style::set_test_style(gentle_core::todo_view::TodoStyle::Line, cx);
    });
    let reply = format!(
        "[Guide](https://example.com/guide)\n\n```rust\nlet x = 1;\n```\n\n{}",
        "More explanation.\n\n".repeat(100)
    );
    view.update_in(cx, |view, window, cx| {
        view.enable_test_composer(cx);
        view.transcript.load_messages(&[json!({
            "role": "assistant", "content": [{"type": "text", "text": reply}]
        })]);
        view.sync_view(cx);
        view.apply_todo(
            vec![gentle_core::tools::TodoTask {
                title: "Check the guide".into(),
                status: "in_progress".into(),
                note: None,
            }],
            cx,
        );
        view.focus_composer(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_input("Check the example.\nCompare with this screenshot:");
    let image = Attachment::from_bytes("example.png", PNG.to_vec()).unwrap();
    view.update_in(cx, |view, window, cx| {
        view.attach(vec![Ok(Loaded::Image(image))], window, cx);
    });
    assert!(drawn(cx, "composer-image-0"));
    let draft = composer_text(&view, cx);
    assert!(draft.contains('\n') && draft.contains("[Image #1]"));
    (view, cx)
}

#[gpui::test]
fn browse_frame_encloses_the_task_header_transcript_and_draft(cx: &mut TestAppContext) {
    let (view, cx) = draft_pane(cx);
    let draft = composer_text(&view, cx);
    let images = image_keys(&view, cx);
    let pane = bounds(cx, super::super::view::DROP_TARGET);
    let viewport = view.read_with(cx, |view, _| view.list.state().viewport_bounds());
    let header = bounds(cx, "todo-line");
    let composer = bounds(cx, "composer-box");
    assert!(header.top() < viewport.top() && composer.bottom() > viewport.bottom());

    cx.simulate_keystrokes("alt-v");
    let frame = bounds(cx, "browse-chat-frame");
    assert_eq!(frame, pane, "the frame follows the outer chat pane");
    for region in [header, viewport, composer, bounds(cx, "composer-image-0")] {
        assert!(frame.top() <= region.top() && frame.bottom() >= region.bottom());
        assert!(frame.left() <= region.left() && frame.right() >= region.right());
    }
    assert_eq!(bounds(cx, "composer-box"), composer);
    assert_eq!(bounds(cx, "todo-line"), header);
    cx.simulate_keystrokes("escape");
    assert!(!drawn(cx, "browse-chat-frame"));
    assert_eq!(composer_text(&view, cx), draft);
    assert_eq!(image_keys(&view, cx), images);
}

#[gpui::test]
fn alt_v_from_the_focused_session_preserves_the_draft(cx: &mut TestAppContext) {
    let (view, cx) = conversation(cx);
    let state = view.read_with(cx, |view, _| view.list.state());
    let draft = composer_text(&view, cx);
    view.update_in(cx, |view, window, cx| {
        window.focus(&view.focus_handle, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| assert!(view.read(cx).focus_handle.is_focused(window)));
    let before = state.logical_scroll_top();
    cx.simulate_keystrokes("alt-v k");
    assert!(drawn(cx, "browse-chat-frame"));
    let after = state.logical_scroll_top();
    assert!((after.item_ix, after.offset_in_item) < (before.item_ix, before.offset_in_item));
    assert_eq!(composer_text(&view, cx), draft);
    cx.simulate_keystrokes("escape");
    assert!(!drawn(cx, "browse-mode"));
    assert_eq!(composer_text(&view, cx), draft);
}
