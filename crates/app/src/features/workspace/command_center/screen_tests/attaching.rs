//! S7: what can be attached in a session's composer can be here, and reaches
//! whoever the message is for.

use std::path::Path;

use gpui_kit::{ClipboardItem, ExternalPaths, FileDropEvent, Image, ImageFormat};
use pi_rpc::remote::relay::{self, Activity};

use super::super::super::all_sessions::tests::listed;
use super::refused::TOLD;
use super::there::ON_BOX;
use super::*;
use crate::features::explorer::ExplorerEvent;

const PASTE: &str = if cfg!(target_os = "macos") {
    "cmd-v"
} else {
    "ctrl-v"
};

pub(super) const LONG: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven";
const FIELD: &str = "command-center-message";
const IMAGE: &str = "composer-image-0";
pub(super) const FILE: &str = "composer-file-0";

/// A PNG as far as its first bytes say; `n` tells it from any other.
fn png(n: u8) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &[n]].concat()
}

impl Home {
    fn pastes(&mut self, item: ClipboardItem) {
        self.cx.update(|_, cx| cx.write_to_clipboard(item));
        self.keys(PASTE);
        self.redraw();
    }

    pub(super) fn pastes_image(&mut self, n: u8) {
        let image = Image::from_bytes(ImageFormat::Png, png(n));
        self.pastes(ClipboardItem::new_image(&image));
    }

    pub(super) fn pastes_text(&mut self, text: &str) {
        self.pastes(ClipboardItem::new_string(text.into()));
    }

    /// `path`, dragged from the system over the field and dropped.
    fn drops_file(&mut self, path: &Path) {
        let position = self.cx.debug_bounds(FIELD).unwrap().center();
        // On its way to the file: after a key, GPUI drops on nothing until the
        // pointer moves over the window.
        self.cx
            .simulate_mouse_move(position, None, Modifiers::none());
        self.cx.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths(vec![path.to_owned()].into()),
        });
        self.redraw();
        assert!(self.shows("drop-veil"), "nothing says that it takes files");
        self.cx.simulate_event(FileDropEvent::Submit { position });
        self.redraw();
        assert!(!self.shows("drop-veil"));
    }

    /// A file called `name`, attached: its path as the agents are told it.
    pub(super) fn attaches(&mut self, name: &str) -> String {
        let path = self.dir.0.join(name);
        std::fs::write(&path, "x").unwrap();
        self.drops_file(&path);
        let cwd = std::env::temp_dir();
        let path = path.strip_prefix(&cwd).unwrap_or(&path);
        path.to_string_lossy().into_owned()
    }

    /// The messages `n`'s backend was sent, whole, once `count` came.
    pub(super) fn prompts(&mut self, n: usize, count: usize) -> Vec<Value> {
        self.sent(n, count);
        let log = std::fs::read_to_string(self.log(n)).unwrap();
        let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
        lines
            .filter(|line: &Value| {
                let message = line["message"].as_str().unwrap_or_default();
                line["type"] == "prompt" && !message.starts_with(PROMPT_COMMAND)
            })
            .collect()
    }

    #[track_caller]
    fn nothing_attached(&mut self) {
        self.redraw();
        assert!(!self.shows(IMAGE) && !self.shows(FILE));
        assert_eq!(self.message(), "");
    }
}

pub(super) fn images(prompt: &Value) -> Vec<String> {
    use base64::Engine as _;
    let bytes = |image: &Value| {
        let data = image["data"].as_str().unwrap();
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap()
    };
    let images = prompt["images"].as_array().into_iter().flatten();
    images
        .map(|image| format!("#{}", bytes(image).last().unwrap()))
        .collect()
}

/// An image, a file and a long text go with the message to a running session,
/// also in the middle of its turn, and leave the field with it.
#[gpui::test]
fn what_is_attached_goes_with_the_message(cx: &mut TestAppContext) {
    for steers in [false, true] {
        let mut home = Home::new(cx);
        if steers {
            home.works(ONE);
        }
        home.target("command-center-target-0");
        home.types("look at");
        home.pastes_image(1);
        home.pastes_text(LONG);
        let file = home.attaches("notes.txt");
        assert_eq!(home.message(), "look at [Image #1] [Pasted text #1] ");
        assert!(home.shows(IMAGE) && home.shows(FILE));
        home.keys("enter");
        home.says("Sent to “One”");
        let sent = home.prompts(ONE, 1);
        let says = format!("look at [Image #1] {LONG}\n\nAttached files:\n- {file}");
        assert_eq!(sent[0]["message"], says);
        assert_eq!(images(&sent[0]), ["#1"]);
        assert_eq!(sent[0]["streamingBehavior"] == "steer", steers);
        home.nothing_attached();
    }
}

/// Files or images alone are a message, to a new session too.
#[gpui::test]
fn files_alone_go_to_a_new_session(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    let file = home.attaches("notes.txt");
    home.keys("enter");
    home.says("Sent to a new session in A");
    let new = home.newest();
    home.back(new);
    home.nothing_attached();
    let sent = home.prompts(new, 1);
    assert_eq!(sent[0]["message"], format!("Attached files:\n- {file}"));
}

/// A session whose tab isn't built gets all of it once it is up.
#[gpui::test]
fn a_session_not_opened_gets_them_once_it_is_up(cx: &mut TestAppContext) {
    let (workspace, cx, started) = launched(cx);
    cx.executor().allow_parking();
    cx.simulate_resize(size(px(1500.), px(1000.)));
    let mut home = Home {
        workspace,
        cx,
        agents: Vec::new(),
        dir: crate::TestDir::new(),
        started,
        marks: 0,
    };
    home.target("command-center-target-0");
    home.pastes_image(1);
    let file = home.attaches("notes.txt");
    home.keys("enter");
    home.nothing_attached();
    let agent = home.workspace.read_with(&home.cx, |ws, _| {
        ws.panes.values().find_map(|pane| pane.session.clone())
    });
    home.agents.push(agent.unwrap());
    home.back(0);
    let sent = home.prompts(0, 1);
    let says = format!("[Image #1]\n\nAttached files:\n- {file}");
    assert_eq!(sent[0]["message"], says);
    assert_eq!(images(&sent[0]), ["#1"]);
}

/// About a subagent, they go to its session with who it is about.
#[gpui::test]
fn they_go_about_a_subagent(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    home.subagents(ONE, &[("a", "Look around", "running")]);
    home.click("command-center-agent-0-0");
    home.redraw();
    home.keys("tab");
    home.click(FIELD);
    home.pastes_image(1);
    home.pastes_text(LONG);
    home.keys("enter");
    let sent = home.prompts(ONE, 1);
    let says = sent[0]["message"].as_str().unwrap();
    assert!(says.contains("Look around"), "{says}");
    assert!(says.contains(&format!("[Image #1] {LONG}")), "{says}");
    assert_eq!(images(&sent[0]), ["#1"]);
}

/// Sent with Enter while it is still being dictated, it goes with them.
#[gpui::test]
fn a_dictated_message_goes_with_them(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    home.offers_voice(ONE, true);
    home.target("command-center-target-0");
    home.pastes_image(1);
    home.records(ONE, 3);
    home.partial(ONE, 4, "hello wor");
    home.keys("enter");
    home.takes_voice(ONE, "voice_stop");
    assert!(home.shows(IMAGE), "it isn't whole yet");
    home.whole(ONE, 5, "Hello world.");
    let sent = home.prompts(ONE, 1);
    assert_eq!(sent[0]["message"], "[Image #1] Hello world.");
    assert_eq!(images(&sent[0]), ["#1"]);
    home.nothing_attached();
}

/// Images go to another machine, to a session there and to a new one. Files
/// don't yet: nothing opens or starts, the screen says why and they stay.
#[gpui::test]
fn another_machine_gets_images_and_no_files(cx: &mut TestAppContext) {
    const WHY: &str = "Files can't go to another machine yet";
    let (mut home, _served, end) = Home::with_box(cx);
    let tabs = home.tabs();
    for to in ["command-center-target-3", ON_BOX] {
        home.target(to);
        home.attaches("notes.txt");
        home.keys("enter");
        home.redraw();
        home.says(WHY);
        assert!(home.shows(FILE));
        assert_eq!(home.tabs(), tabs);
        let explorer = home
            .workspace
            .read_with(&home.cx, |ws, _| ws.overlay.is_some());
        assert!(!explorer, "it asks for no folder");
        home.click("file-remove-0");
        home.redraw();
        assert!(!home.shows(FILE));
    }
    home.pastes_image(1);
    home.keys("enter");
    home.picks(ExplorerEvent::OpenAgent("/srv/app".into()));
    let open = home.asked_all(&end, "open", 1);
    let new = listed("new", Activity::Idle, Some("/srv/app"));
    end.send(&relay::sessions(&[new])).unwrap();
    end.send(&relay::opened(open[0]["id"].as_str().unwrap(), "new"))
        .unwrap();
    home.comes_to_say("Sent to a new session on box");
    home.nothing_attached();
    let snapshot = relay::snapshot("new", json!([]), json!({"sessionId": "s9"}), Vec::new());
    end.send(&snapshot).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let sent = loop {
        let mut asked = home.asked_all(&end, "request", 1).into_iter();
        if let Some(sent) = asked.find(|asked| asked["command"]["message"] == "[Image #1]") {
            break sent;
        }
        assert!(Instant::now() < deadline, "it never came");
    };
    assert_eq!(images(&sent["command"]), ["#1"]);
}

/// Refused by its agent, all of it is in the field again; with something else
/// written there, it waits with its images, and put back they are numbered
/// after the ones there.
#[gpui::test]
fn a_refusal_gives_everything_back(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    home.answering(ONE, "look at");
    home.target("command-center-target-0");
    home.types("look at");
    home.pastes_image(1);
    home.pastes_text(LONG);
    home.attaches("notes.txt");
    home.keys("enter");
    home.comes_to_say(TOLD);
    assert_eq!(home.message(), "look at [Image #1] [Pasted text #1]");
    assert!(home.shows(IMAGE) && home.shows(FILE));

    home.holds(ONE, true);
    home.keys("enter");
    home.nothing_attached();
    home.pastes_image(2);
    home.holds(ONE, false);
    home.comes_to_say(&format!("One: {TOLD}"));
    assert_eq!(home.message(), "[Image #1] ");
    home.click("command-center-put-back");
    home.redraw();
    assert_eq!(
        home.message(),
        "[Image #1] \nlook at [Image #2] [Pasted text #1]"
    );
    assert!(home.shows("composer-image-1") && home.shows(FILE));
    std::fs::write(home.dir.0.join("0.jsonl.no"), "nothing at all").unwrap();
    home.keys("enter");
    let sent = home.prompts(ONE, 3);
    assert_eq!(images(&sent[2]), ["#2", "#1"]);
}

/// What a session's composer refuses is refused with the same words, and
/// stays: images for a model that takes none, anything beside a `!command`, a
/// folder, and a file that is gone by the time it is sent.
#[gpui::test]
fn what_a_session_refuses_is_refused_and_stays(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    home.target("command-center-target-0");
    let agent = home.agents[ONE].clone();
    home.cx
        .update(|_, cx| agent.update(cx, |agent, _| agent.takes_no_images("Blind")));
    home.pastes_image(1);
    home.keys("enter");
    home.redraw();
    home.says("Blind does not accept images.");
    assert!(home.shows(IMAGE));
    home.keys(SELECT_ALL);
    home.keys("backspace");
    home.redraw();
    assert!(!home.shows(IMAGE), "without its chip it is gone");

    let file = home.attaches("notes.txt");
    home.types("!ls");
    home.keys("enter");
    home.redraw();
    home.says("Shell commands cannot carry attachments.");
    assert!(home.shows(FILE));
    home.keys(SELECT_ALL);
    home.types("read it");

    let folder = home.dir.0.join("shots");
    std::fs::create_dir(&folder).unwrap();
    home.drops_file(&folder);
    home.says("shots is a folder; attach files instead.");

    std::fs::remove_file(home.dir.0.join("notes.txt")).unwrap();
    home.keys("enter");
    home.comes_to_say("notes.txt is no longer there");
    assert!(home.shows(FILE), "{file}");
    assert_eq!(home.message(), "read it");
    assert!(home.sent(ONE, 0).is_empty());
}

/// An answer is text: a long paste goes whole, and images and files are
/// refused, with the question still waiting.
#[gpui::test]
fn an_answer_takes_a_long_text_and_nothing_else(cx: &mut TestAppContext) {
    let mut home = Home::new(cx);
    home.ask(ONE, "q", write("Why?"));
    home.click("command-center-row-1");
    home.redraw();
    home.click(FIELD);
    home.attaches("notes.txt");
    home.pastes_text(LONG);
    home.keys("enter");
    home.redraw();
    home.says("An answer is only text");
    assert!(home.shows(FILE));
    assert_eq!(home.message(), "[Pasted text #1] ");
    assert!(home.sent(ONE, 0).is_empty());
    home.click("file-remove-0");
    home.redraw();
    home.click(FIELD);
    home.keys("enter");
    assert_eq!(home.sent(ONE, 1), [json!(["q", LONG])]);
}
