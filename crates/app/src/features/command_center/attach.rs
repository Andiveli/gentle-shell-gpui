//! What goes with the message: images, files and long pastes, as in a
//! session's composer and with the same rules. Which of them its recipient
//! can take is known when it is sent.

use std::path::{Path, PathBuf};

use gpui_kit::*;

use super::{CommandCenter, CommandCenterEvent, Note};
use crate::features::session::attach::{self, Tile};
use crate::features::session::attachments::{
    self, AttachedFile, Attachment, Kind, Loaded, PastedText, Rejection,
};
use crate::features::session::message::{Attached, Message};
use crate::features::workspaces::{self, SavedMessage};

/// What `image` is kept as while its message isn't sent.
pub fn image_name(image: &Attachment) -> String {
    format!("{:016x}", image.key)
}

/// The message that was saved as `saved`, and whether an image of it couldn't
/// be read again: it goes without that one.
pub(super) fn restored(saved: &SavedMessage) -> (Message, bool) {
    let mut text = saved.text.clone();
    let mut images = Vec::new();
    for name in &saved.images {
        let bytes = workspaces::load_image(name);
        match bytes.and_then(|bytes| Attachment::from_bytes(name, bytes).ok()) {
            Some(image) => images.push(image),
            None => text = attachments::remove_token(&text, Kind::Image, images.len() + 1),
        }
    }
    let lost = images.len() < saved.images.len();
    let files = saved.files.iter().map(|file| AttachedFile {
        name: attachments::file_name(&file.path),
        path: file.path.clone(),
        canonical: file.canonical.clone(),
        bytes: file.bytes,
    });
    let attached = Attached {
        images,
        files: files.collect(),
        pasted: saved.pasted.iter().cloned().map(PastedText::new).collect(),
    };
    (Message::new(text, attached), lost)
}

impl CommandCenter {
    /// The images of every message that is saved, unsent.
    pub fn unsent_images(&self) -> impl Iterator<Item = &Attachment> {
        let returned = self.returned.iter().map(|back| &back.message);
        let starting = self.starting.iter().map(|start| &start.message);
        let apart = returned.chain(starting).map(|message| &message.attached);
        let all = std::iter::once(&self.attached).chain(apart);
        all.flat_map(|attached| &attached.images)
    }

    /// What is written, with what goes with it.
    pub(super) fn composed(&self, cx: &App) -> Message {
        let text = self.message.read(cx).value().trim().to_string();
        Message::new(text, self.attached.clone())
    }

    /// Whether the field has `message`, and nothing else.
    pub(super) fn has(&self, message: &Message, cx: &App) -> bool {
        let text = self.message.read(cx).value();
        text.trim() == message.text && self.attached.same(&message.attached)
    }

    /// What is in the field changed: it isn't what was sent any more, and is
    /// to be saved.
    pub(super) fn edited(&mut self, cx: &mut Context<Self>) {
        for start in &mut self.starting {
            start.left = false;
        }
        cx.emit(CommandCenterEvent::Unsent);
        cx.notify();
    }

    /// Put `text` in the field, with its chips and the caret at byte `caret`.
    pub(super) fn set_text(
        &mut self,
        text: String,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let beside = self.attached.beside(&self.message);
        let content = beside.content(&text, Vec::new());
        self.message.update(cx, |input, cx| {
            input.set_value(content, window, cx);
            input.set_selected_range(caret..caret, cx);
        });
    }

    /// After an edit: what lost its chip goes.
    pub(super) fn sync_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((text, caret)) = self.attached.beside(&self.message).sync(cx) {
            self.set_text(text, caret, window, cx);
        }
    }

    fn attach(
        &mut self,
        loaded: Vec<Result<Loaded, Rejection>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut beside = self.attached.beside(&self.message);
        let refused = beside.attach(loaded, window, cx);
        self.note = refused.map(Note::refused);
        self.focus_message(window, cx);
        self.edited(cx);
    }

    pub(super) fn attach_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        // Who gets them may change: only the file's own name is judged now,
        // and how its path reads in their folder once it is sent.
        let load = |path: PathBuf| {
            let folder = path.parent().unwrap_or(Path::new(""));
            attachments::load_path(&path, folder, None)
        };
        let load = move || paths.into_iter().map(load).collect();
        attach::read(load, Self::attach, window, cx);
    }

    /// The field's paste hook, as a session's composer has it; false: it
    /// pastes as text.
    pub(super) fn paste(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((images, paths)) = attach::copied(item) else {
            let Some(text) = item.text() else {
                return false;
            };
            let mut beside = self.attached.beside(&self.message);
            let kept = beside.paste_text(text, window, cx);
            if kept {
                self.edited(cx);
            }
            return kept;
        };
        if !images.is_empty() {
            attach::read_copied(images, Self::attach, window, cx);
        }
        self.attach_paths(paths, window, cx);
        true
    }

    /// Ask for files or images to attach.
    pub(super) fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        attach::pick(Self::attach_paths, window, cx);
    }

    /// Drop what a tile over the field shows.
    pub(super) fn detach(&mut self, tile: Tile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.attached.beside(&self.message).remove(tile, cx) {
            let end = text.len();
            self.set_text(text, end, window, cx);
        }
        self.focus_message(window, cx);
        self.edited(cx);
    }

    /// Show or take away the veil, as files are dragged `over` the screen.
    pub(super) fn follow_file_drag(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.drop_over != over {
            self.drop_over = over;
            cx.notify();
        }
    }
}
