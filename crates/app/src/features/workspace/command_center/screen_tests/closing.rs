//! Session actions, S1: a session is closed from its panel, that one alone,
//! and the user stays in the Command center with what was written.

use gentle_core::workspaces::LastTabClose;
use gpui_kit::component::WindowExt as _;
use pi_rpc::remote::relay::{self, Activity, SessionInfo};
use pi_rpc::remote::{Connection, plain};

use super::super::super::all_sessions::tests::{Served, listed, serve};
use super::super::super::last_tab::Choice;
use super::super::super::{SplitAxis, TabState};
use super::super::tests::change_saved;
use super::*;
use crate::features::workspaces::{SavedPane, SavedTab};
use crate::shared::pane::{PaneKind, PaneTree};

const CLOSE: &str = "command-center-close-session";

fn there(id: &str, doing: Activity) -> SessionInfo {
    listed(id, doing, Some("/srv/app"))
}

impl Home {
    /// [`Self::pair`] and the machine `box`, which lists `sessions` and, with
    /// `undo`, can bring back one it closed: with its end of the connection.
    /// Tabs follow their sessions for real.
    fn with_closing_box(
        cx: &mut TestAppContext,
        undo: bool,
        sessions: &[SessionInfo],
    ) -> (Self, Served, Connection) {
        let mut home = Self::pair(cx);
        let served = serve(Vec::new(), sessions.to_vec(), &mut home.cx);
        let mut hello = plain::hello();
        hello["closeUndo"] = json!(undo);
        let end = home.answers_as(&served.1.fingerprint, hello, sessions);
        home.cx
            .update(|_, cx| cx.remove_global::<InertTestBackend>());
        (home, served, end)
    }

    fn closes(&mut self) {
        self.redraw();
        self.click(CLOSE);
        self.redraw();
    }

    fn asking(&mut self) -> bool {
        self.cx.update(|window, cx| window.has_active_dialog(cx))
    }

    /// The question is answered by `answer`, and gone.
    #[track_caller]
    fn answered(&mut self, answer: impl FnOnce(&mut Self)) {
        assert!(self.asking());
        answer(self);
        let executor = self.cx.executor();
        executor.advance_clock(Duration::from_millis(500));
        self.redraw();
        assert!(!self.asking());
    }

    /// What was closed last comes back.
    fn undoes(&mut self) {
        act(&self.workspace, &mut self.cx, |ws, window, cx| {
            ws.reopen_closed(window, cx)
        });
    }
}

/// S1c, S1e: a quiet one closes at once, with the notice that brings it back.
/// The Command center stays, and what was written goes to nobody.
#[gpui::test]
fn a_quiet_session_closes_at_once(cx: &mut TestAppContext) {
    let mut home = Home::pair(cx);
    home.chooses("One");
    home.types("half a thought");
    home.closes();
    assert!(!home.asking());
    assert!(at_home(&home.workspace, &mut home.cx));
    assert_eq!((home.tabs(), home.toasts()), (2, 1));
    home.says("This session closed");
    assert!(!home.shows(CLOSE), "it is closed already");
    home.types("!");
    home.keys("enter");
    home.redraw();
    assert_eq!(home.message(), "half a thought!");
    assert!(home.sent(TWO, 0).is_empty() && home.sent(THREE, 0).is_empty());

    home.undoes();
    assert_eq!(home.tabs(), 3);
}

/// S1a: it is the last action, loaded or not, and fits with the others at any
/// width and interface size.
#[gpui::test]
fn it_is_the_last_action(cx: &mut TestAppContext) {
    let mut home = Home::pair(cx);
    home.quiet(1);
    for (name, others) in [
        ("One", &["command-center-open"][..]),
        ("Quiet 0", &["command-center-load", "command-center-open"]),
    ] {
        home.resized(1500., 1000., 1.);
        home.chooses(name);
        home.says("\"Close session\"");
        for (width, scale) in [(1500., 0.8), (1500., 1.5), (500., 1.), (500., 1.5)] {
            home.resized(width, 1000., scale);
            let panel = home.bounds("command-center-panel");
            let close = home.bounds(CLOSE);
            assert!(close.left() >= panel.left() && close.right() <= panel.right());
            for other in others {
                let other = home.bounds(other);
                let after = close.top() > other.top()
                    || (close.top() == other.top() && close.left() >= other.right());
                assert!(after, "{name}, {width} at {scale}: {close:?}, {other:?}");
            }
        }
    }
}

/// S1a: neither a subagent nor one out of reach has it.
#[gpui::test]
fn what_cannot_be_closed_does_not_offer_it(cx: &mut TestAppContext) {
    let far = [there("far", Activity::Idle)];
    let (mut home, served, _end) = Home::with_closing_box(cx, true, &far);
    home.chooses("far");
    home.redraw();
    assert!(home.shows(CLOSE));
    home.loses(&served);
    assert!(!home.shows(CLOSE), "out of reach");

    let activity = json!({"schema": "gentle-agents.activity/v1", "summary": {}, "tasks": [
        {"summary": {"id": "a", "agent": "explore", "label": "Map", "status": "completed"}}]});
    let widget = UiMethod::SetWidget {
        key: "gentle-agents".into(),
        lines: Some(vec![activity.to_string()]),
        placement: None,
    };
    home.ask(ONE, "a", widget);
    home.chooses("One");
    home.redraw();
    assert!(home.shows(CLOSE));
    let agents = [
        "command-center-agent-0-0",
        "command-center-agent-1-0",
        "command-center-agent-2-0",
    ];
    let agent = agents.into_iter().find(|agent| home.shows(agent));
    home.click(agent.expect("its card shows it"));
    home.redraw();
    home.says("Subagent of “One”");
    assert!(!home.shows(CLOSE), "a subagent");
}

/// S1b: of a split tab, only its pane goes.
#[gpui::test]
fn the_other_panes_of_a_split_stay(cx: &mut TestAppContext) {
    for shown in [0, 1] {
        let mut home = Home::pair(cx);
        let two = act(&home.workspace, &mut home.cx, |ws, window, cx| {
            let second = ws.spaces[0].tabs.remove(1);
            let (one, two) = (ws.spaces[0].tabs[0].leaves()[0], second.leaves()[0]);
            ws.spaces[0].tabs[0].state.set_built(
                PaneTree::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(PaneTree::Leaf(one)),
                    second: Box::new(PaneTree::Leaf(two)),
                },
                one,
            );
            ws.spaces[0].active = 0;
            // Also from another workspace.
            ws.go_to_workspace(shown + 1, window, cx);
            ws.show_command_center(window, cx);
            two
        });
        home.chooses("One");
        home.closes();
        assert!(!home.asking());
        assert_eq!(home.tabs(), 2);
        let left = home
            .workspace
            .read_with(&home.cx, |ws, _| ws.spaces[0].tabs[0].leaves());
        assert_eq!(left, [two]);
        home.says("This session closed");
        assert!(home.sent(TWO, 0).is_empty(), "it still runs");
    }
}

/// S1b: a tab of two sessions, not built yet, closes none of them: closing it
/// would take both.
#[gpui::test]
fn one_of_an_unbuilt_split_waits_until_it_is_loaded(cx: &mut TestAppContext) {
    let mut home = Home::with_quiet(cx, 1);
    act(&home.workspace, &mut home.cx, |ws, _, cx| {
        let pane = |title: &str| {
            Box::new(PaneTree::Leaf(SavedPane {
                kind: PaneKind::Agent,
                cwd: std::env::temp_dir(),
                path: None,
                session: None,
                title: Some(title.into()),
                served: None,
            }))
        };
        let layout = PaneTree::Split {
            axis: SplitAxis::Horizontal,
            ratio: 0.5,
            first: pane("Left"),
            second: pane("Right"),
        };
        ws.spaces[0].tabs.last_mut().unwrap().state = TabState::Unbuilt(SavedTab {
            stamps: Default::default(),
            layout,
            pinned: false,
            focused: 0,
        });
        cx.notify();
    });
    home.chooses("Left");
    home.redraw();
    assert!(!home.shows(CLOSE));
    home.click("command-center-load");
    home.redraw();
    assert!(home.shows(CLOSE));
}

/// S1b, S1c: one not loaded, alone in its tab, closes with its tab, and its
/// server is told once. It starts nothing.
#[gpui::test]
fn one_not_loaded_closes_with_its_tab(cx: &mut TestAppContext) {
    let mut home = Home::with_quiet(cx, 2);
    let here = [listed("q", Activity::Idle, None)];
    let _served = serve(here.to_vec(), Vec::new(), &mut home.cx);
    let mut hello = plain::hello();
    hello["closeUndo"] = json!(true);
    let end = home.answers_as(gentle_core::remote_machines::THIS_MACHINE, hello, &here);
    act(&home.workspace, &mut home.cx, |ws, _, cx| {
        change_saved(ws, 100, |pane| pane.served = Some("q".into()));
        cx.notify();
    });
    home.chooses("Quiet 0");
    home.closes();
    assert!(!home.asking());
    assert_eq!((home.tabs(), home.started.get()), (4, 0));
    let mut closed = home.asked_all(&end, "close", 1);
    closed.extend(home.asked_all(&end, "close", 0));
    let close = json!({"type": "close", "session": "q", "undo": 300});
    assert_eq!(closed, [close]);
    home.says("This session closed");
    home.undoes();
    assert_eq!(home.tabs(), 5);
}

/// S1b, S1e: the last tab of a workspace that isn't shown, whatever the user
/// chose for one closed from its tab: the workspace stays, nothing asks about
/// it, and the notice still brings the session back.
#[gpui::test]
fn the_last_tab_of_another_workspace_asks_nothing(cx: &mut TestAppContext) {
    for choice in [LastTabClose::Ask, LastTabClose::CloseWorkspace] {
        let mut home = Home::pair(cx);
        home.attached_to(THREE, "s3", json!([]));
        home.titled(THREE, "Three");
        home.cx.update(|_, cx| cx.set_global(Choice(choice)));
        home.chooses("Three");
        home.types("kept");
        home.closes();
        assert!(!home.asking());
        assert!(at_home(&home.workspace, &mut home.cx));
        assert_eq!(home.message(), "kept");
        home.workspace.read_with(&home.cx, |ws, _| {
            let tabs: Vec<_> = ws.spaces.iter().map(|space| space.tabs.len()).collect();
            assert_eq!((tabs, ws.current), (vec![2, 0], 0));
        });
        home.undoes();
        assert_eq!(home.tabs(), 3);
    }
}

/// S1d: what would be cut short asks first, and says it. Esc changes nothing.
#[gpui::test]
fn what_is_cut_short_asks_first(cx: &mut TestAppContext) {
    let subagent = json!({"schema": "gentle-agents.activity/v1", "summary": {}, "tasks": [
        {"summary": {"id": "a", "agent": "explore", "label": "Map", "status": "running"}}]});
    let working = Incoming::Event(json!({"type": "agent_start"}));
    let asks = |method| {
        Incoming::Ui(UiRequest {
            id: "q".into(),
            timeout: None,
            method,
        })
    };
    let subagents = asks(UiMethod::SetWidget {
        key: "gentle-agents".into(),
        lines: Some(vec![subagent.to_string()]),
        placement: None,
    });
    for (doing, says) in [
        (working, "It is working"),
        (subagents, "Its subagents are working"),
        (asks(confirm()), "It waits for your answer"),
    ] {
        let mut home = Home::pair(cx);
        home.feed(ONE, [doing]);
        home.chooses("One");
        home.types("half a thought");
        home.closes();
        home.says("Close “One”?");
        home.says(says);
        home.says("The conversation is kept");
        home.says("\"Cancel\"");
        home.answered(|home| home.keys("escape"));
        assert_eq!((home.tabs(), home.toasts()), (3, 0));
        assert_eq!(home.talks_to(), "One");
        assert_eq!(home.message(), "half a thought");
        assert!(home.sent(ONE, 0).is_empty());

        home.closes();
        home.answered(|home| home.keys("enter"));
        assert_eq!((home.tabs(), home.toasts()), (2, 1));
        assert!(at_home(&home.workspace, &mut home.cx));
        assert_eq!(home.message(), "half a thought");
        home.says("This session closed");
    }
}

/// S1d: so does one that starts with a message for it.
#[gpui::test]
fn a_waiting_message_asks_first(cx: &mut TestAppContext) {
    let mut home = Home::pair(cx);
    home.types("fix the build");
    home.keys("enter");
    home.redraw();
    assert_eq!(home.tabs(), 4);
    home.click("command-center-sent-open");
    home.back_home();
    let shown = home.workspace.read_with(&home.cx, |ws, cx| {
        let tab = ws.spaces[0].tabs.last().unwrap();
        ws.panes[&tab.leaves()[0]]
            .session
            .clone()
            .unwrap()
            .read(cx)
            .holds_message()
    });
    assert!(shown);
    let starting = home.card_starting();
    home.chooses(&starting);
    home.closes();
    home.says("It is starting");
    home.says("A message still waits for it");
    home.answered(|home| home.keys("escape"));
    assert_eq!(home.tabs(), 4);
    home.closes();
    home.answered(|home| home.keys("enter"));
    assert_eq!(home.tabs(), 3);
}

impl Home {
    /// The name of the session that is starting.
    fn card_starting(&mut self) -> String {
        self.redraw();
        let cards = self.labels("command-center-card");
        let card = cards.iter().find(|card| card.contains(", starting"));
        let card = card.unwrap_or_else(|| panic!("none starts: {cards:?}"));
        card.split(", ").next().unwrap().to_owned()
    }
}

/// S1c: one no tab has closes on its server, which keeps it 300 s, and the
/// notice brings it back in a tab that follows it.
#[gpui::test]
fn a_session_only_listed_closes_with_undo(cx: &mut TestAppContext) {
    let both = [there("far", Activity::Idle), there("other", Activity::Idle)];
    let (mut home, _served, end) = Home::with_closing_box(cx, true, &both);
    home.chooses("far");
    home.types("kept");
    home.closes();
    assert!(!home.asking());
    let closed = home.asked_all(&end, "close", 1);
    let close = json!({"type": "close", "session": "far", "undo": 300});
    assert_eq!(closed, [close]);
    assert!(at_home(&home.workspace, &mut home.cx));
    assert_eq!((home.tabs(), home.toasts()), (3, 1));
    home.says("This session closed");
    assert_eq!(home.message(), "kept");
    home.undoes();
    assert_eq!(home.asked_all(&end, "attach", 1)[0]["session"], "far");
    assert_eq!(home.tabs(), 4);
}

/// S1c, S1d: where its server can't undo, one no tab has asks first and says
/// so, with what is cut short.
#[gpui::test]
fn a_session_only_listed_asks_without_undo(cx: &mut TestAppContext) {
    let far = [there("far", Activity::Working)];
    let (mut home, _served, end) = Home::with_closing_box(cx, false, &far);
    home.chooses("far");
    home.closes();
    home.says("Close “far”?");
    home.says("It is working");
    home.says("can't be undone");
    home.answered(|home| home.keys("escape"));
    assert!(home.asked_all(&end, "close", 0).is_empty());
    home.closes();
    home.answered(|home| home.keys("enter"));
    let closed = home.asked_all(&end, "close", 1);
    assert_eq!(closed, [json!({"type": "close", "session": "far"})]);
}

/// S1c: the tab of a session whose server can't undo asks what the app asks
/// today. Left running, its session stays the one chosen; ended, it closes.
#[gpui::test]
fn a_tab_whose_server_cannot_undo_asks_as_today(cx: &mut TestAppContext) {
    for (answer, ends) in [("remote-close-leave", false), ("remote-close-end", true)] {
        let far = [there("far", Activity::Idle)];
        let (mut home, _served, end) = Home::with_closing_box(cx, false, &far);
        home.chooses("far");
        home.click("command-center-load");
        assert_eq!(home.asked_all(&end, "attach", 1).len(), 1);
        let snapshot = relay::snapshot("far", json!([]), json!({"sessionId": "s9"}), Vec::new());
        end.send(&snapshot).unwrap();
        home.until("loaded", |home| !home.shows("command-center-load"));
        assert_eq!(home.tabs(), 4);
        home.closes();
        home.says("Its agent is running on box");
        home.answered(|home| home.keys("escape"));
        assert_eq!(home.tabs(), 4);
        home.closes();
        home.answered(|home| home.click(answer));
        assert_eq!(home.tabs(), 3);
        assert!(at_home(&home.workspace, &mut home.cx));
        let closed = home.asked_all(&end, "close", ends.into());
        if ends {
            assert_eq!(closed, [json!({"type": "close", "session": "far"})]);
        } else {
            assert!(closed.is_empty());
            assert_eq!(home.talks_to(), "far");
            home.quiet_about("This session closed");
        }
    }
}

/// S1f: another device follows it, so its server only lets go of this one: it
/// is there again, and a notice says why. The same when the connection ends
/// before it answers.
#[gpui::test]
fn a_server_that_does_not_close_it_is_told(cx: &mut TestAppContext) {
    let far = [there("far", Activity::Idle)];
    let (mut home, served, end) = Home::with_closing_box(cx, true, &far);
    home.chooses("far");
    home.closes();
    let asked = home.asked_all(&end, "request", 1);
    end.send(&relay::sessions(&far)).unwrap();
    let id = asked[0]["id"].as_str().unwrap();
    let told = json!({"type": "response", "command": "get_session_details", "success": true});
    end.send(&relay::response("far", id, told)).unwrap();
    home.comes_to_say("“far” didn't close");
    let executor = home.cx.executor();
    executor.advance_clock(Duration::from_millis(500));
    home.redraw();
    assert_eq!(home.toasts(), 0, "it can't say that it closed");
    home.quiet_about("This session closed");
    assert_eq!(home.talks_to(), "far");

    home.closes();
    home.drops(&served.1.fingerprint);
    home.comes_to_say("before it said whether “far” closed");
}

/// S1f: a machine lost while the question was there closes nothing: neither
/// the session nor its tab.
#[gpui::test]
fn a_machine_lost_meanwhile_closes_nothing(cx: &mut TestAppContext) {
    let far = [there("far", Activity::Working)];
    let (mut home, served, _end) = Home::with_closing_box(cx, true, &far);
    home.chooses("far");
    home.click("command-center-load");
    home.redraw();
    assert_eq!(home.tabs(), 4);
    home.closes();
    home.loses(&served);
    home.answered(|home| home.keys("enter"));
    assert_eq!(home.tabs(), 4);
    home.says("“far” didn't close");
}
