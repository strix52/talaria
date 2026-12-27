mod editor;
mod storage;

use std::time::Duration;

use gpui::{Context, Div, Keystroke, Task, div, prelude::*, px};

use crate::confirm::Confirm;
use crate::controls;
use crate::glyphs;
use crate::launcher::Launcher;
use crate::search::input_for;
use crate::theme::{self, Theme};

use super::{Commands, KeyOutcome};
use editor::Editor;
use storage::{NoteId, OrderedStore, SaveOutcome, normalize, title};

pub const ID: &str = "note";
const SAVE_DELAY: Duration = Duration::from_millis(400);
const LIMIT_HINT_DURATION: Duration = Duration::from_secs(3);
const TAB_MAX_WIDTH: f32 = 112.0;
const TAB_GAP: f32 = 4.0;
const LIMIT_MESSAGE: &str = "5 notes is the limit. Delete one to make room.";

struct Note {
    id: NoteId,
    text: String,
    /// True when `text` has edits not yet queued for disk.
    dirty: bool,
    /// Revision of the in-flight async save for `text`, if any.
    pending_save: Option<u64>,
}

impl Note {
    fn clean(id: NoteId, text: String) -> Self {
        Self {
            id,
            text,
            dirty: false,
            pending_save: None,
        }
    }
}

pub struct Pad {
    store: OrderedStore,
    editor: Editor,
    notes: Vec<Note>,
    active: Option<usize>,
    timer: Option<Task<()>>,
    pending_drops: usize,
    status: Option<String>,
    limit_hint: Option<Task<()>>,
}

impl Pad {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        let input = input_for(cx);
        cx.observe(&input, |this, _, cx| this.commands.note.input_changed(cx))
            .detach();
        Self {
            store: OrderedStore::new(&linows_backend::startup::data_dir()),
            editor: Editor::new(input),
            notes: Vec::new(),
            active: None,
            timer: None,
            pending_drops: 0,
            status: None,
            limit_hint: None,
        }
    }

    pub fn focus(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.editor.input.read(cx).focus_handle.clone()
    }

    pub fn enter(&mut self, prefill: &str, cx: &mut Context<Launcher>) {
        if !self.leave(cx) {
            return;
        }
        self.status = None;
        self.limit_hint = None;
        let previous = self.active.map(|index| self.notes[index].id);
        match self.store.list() {
            Ok(notes) => {
                self.notes = notes
                    .into_iter()
                    .map(|(id, text)| Note::clean(id, text))
                    .collect();
                self.active = None;
                if let Some(index) = self
                    .notes
                    .iter()
                    .position(|note| Some(note.id) == previous)
                    .or_else(|| (!self.notes.is_empty()).then_some(0))
                {
                    self.open(index, cx);
                }
                if !prefill.is_empty() || self.notes.is_empty() {
                    self.create(&normalize(prefill), true, cx);
                }
            }
            Err(err) => self.error("Could not read notes", err, cx),
        }
    }

    fn open(&mut self, index: usize, cx: &mut Context<Launcher>) {
        self.active = Some(index);
        self.editor.reset(&self.notes[index].text, cx);
        cx.notify();
    }

    fn switch(&mut self, index: usize, cx: &mut Context<Launcher>) {
        let Some(target_id) = self.notes.get(index).map(|note| note.id) else {
            return;
        };
        if self.active == Some(index) {
            return;
        }
        self.timer = None;
        self.capture(cx);
        if let Some(active) = self.active {
            let active_id = self.notes[active].id;
            let empty = self.notes[active].text.trim().is_empty();
            if empty && self.editor.input.read(cx).marked_range().is_none() {
                self.notes.remove(active);
                self.active = None;
                self.enqueue_drop_empty(active_id, cx);
            } else if self.notes[active].dirty {
                self.enqueue_save(active, cx);
            }
        }
        self.status = None;
        self.limit_hint = None;
        if let Some(target_index) = self.notes.iter().position(|note| note.id == target_id) {
            self.open(target_index, cx);
        }
    }

    fn create(&mut self, text: &str, append_at_limit: bool, cx: &mut Context<Launcher>) {
        if !self.leave(cx) {
            return;
        }
        self.limit_hint = None;
        match self.store.create(text) {
            Ok(Some(id)) => {
                self.status = None;
                let index = self.notes.partition_point(|other| other.id < id);
                self.notes.insert(index, Note::clean(id, text.to_owned()));
                self.open(index, cx);
            }
            Ok(None) if append_at_limit && self.active.is_some() => {
                self.editor.input.update(cx, |input, cx| {
                    input.end(false, cx);
                    if !input.text().is_empty() && !input.text().ends_with('\n') {
                        input.insert("\n", cx);
                    }
                    input.insert(text, cx);
                });
                self.timer = None;
                self.capture(cx);
                if let Some(active) = self.active
                    && self.notes[active].dirty
                {
                    self.enqueue_save(active, cx);
                }
                self.status = None;
            }
            Ok(None) if !append_at_limit => self.show_limit_hint(cx),
            Ok(None) => {}
            Err(err) => self.error("Could not create a note", err, cx),
        }
        cx.notify();
    }

    fn show_limit_hint(&mut self, cx: &mut Context<Launcher>) {
        self.limit_hint = Some(cx.spawn(async move |launcher, cx| {
            cx.background_executor().timer(LIMIT_HINT_DURATION).await;
            let _ = launcher.update(cx, |this, cx| {
                this.commands.note.limit_hint = None;
                cx.notify();
            });
        }));
    }

    /// Ctrl+Delete or the tab's ×: the launcher's confirm bar asks, as for
    /// every other destructive step. Yes deletes the note asked about, even
    /// if a click moved to another tab meanwhile.
    fn ask_delete(&mut self, cx: &mut Context<Launcher>) {
        self.limit_hint = None;
        let Some(index) = self.active else {
            return;
        };
        let id = self.notes[index].id;
        let name = title(&self.notes[index].text).to_owned();
        let launcher = cx.entity();
        // Deferred: the launcher is mid-update while this pad runs.
        cx.defer(move |cx| {
            launcher.update(cx, |this, cx| {
                this.ask(
                    Confirm {
                        title: "Delete this note?".into(),
                        detail: name,
                        glyph: Some(glyphs::TRASH),
                        on_yes: Some(Box::new(move |this, cx| this.commands.note.delete(id, cx))),
                    },
                    cx,
                );
            });
        });
    }

    fn delete(&mut self, id: NoteId, cx: &mut Context<Launcher>) {
        let Some(index) = self.notes.iter().position(|other| other.id == id) else {
            return;
        };
        match self.store.delete_sync(id) {
            Ok(()) => {
                let was_active = self.active == Some(index);
                self.notes.remove(index);
                if was_active {
                    self.timer = None;
                    self.status = None;
                    if self.notes.is_empty() {
                        self.active = None;
                        self.editor.reset("", cx);
                    } else {
                        self.open(index.min(self.notes.len() - 1), cx);
                    }
                } else if let Some(active) = self.active.filter(|&a| a > index) {
                    self.active = Some(active - 1);
                }
            }
            Err(err) => self.error("Could not delete the note", err, cx),
        }
        cx.notify();
    }

    fn capture(&mut self, cx: &gpui::App) -> bool {
        let Some(index) = self.active else {
            return false;
        };
        let input = self.editor.input.read(cx);
        // Wait for IME to commit so an unfinished composition never reaches disk.
        if input.marked_range().is_some() || input.text() == self.notes[index].text {
            return false;
        }
        let note = &mut self.notes[index];
        note.text = input.text().to_owned();
        note.dirty = true;
        note.pending_save = None;
        true
    }

    fn input_changed(&mut self, cx: &mut Context<Launcher>) {
        if self.capture(cx) {
            self.timer = Some(cx.spawn(async move |launcher, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                let _ = launcher.update(cx, |this, cx| this.commands.note.autosave(cx));
            }));
        }
    }

    fn autosave(&mut self, cx: &mut Context<Launcher>) {
        if let Some(index) = self.active
            && self.notes[index].dirty
        {
            self.enqueue_save(index, cx);
        }
    }

    fn enqueue_save(&mut self, index: usize, cx: &mut Context<Launcher>) {
        let id = self.notes[index].id;
        let text = self.notes[index].text.clone();
        let (rev, rx) = self.store.save_async(id, text);
        let note = &mut self.notes[index];
        note.dirty = false;
        note.pending_save = Some(rev);
        cx.spawn(async move |launcher, cx| {
            let outcome = rx.recv().await;
            let _ = launcher.update(cx, |this, cx| {
                this.commands.note.finish_async_save(id, rev, outcome, cx);
            });
        })
        .detach();
    }

    fn finish_async_save(
        &mut self,
        id: NoteId,
        rev: u64,
        outcome: Result<SaveOutcome, async_channel::RecvError>,
        cx: &mut Context<Launcher>,
    ) {
        let Some(index) = self.notes.iter().position(|note| note.id == id) else {
            return;
        };
        if self.notes[index].pending_save != Some(rev) {
            return;
        }
        match outcome {
            Ok(SaveOutcome::Saved) => {
                self.notes[index].pending_save = None;
                self.clear_save_error(cx);
            }
            Ok(SaveOutcome::Error(err)) => {
                self.notes[index].pending_save = None;
                self.notes[index].dirty = true;
                self.error("Could not save the note", err, cx);
            }
            Ok(SaveOutcome::Superseded) | Err(_) => {
                // Only reachable if a later op (e.g. a failed delete) bumped
                // the slot revision without saving this text.
                self.notes[index].pending_save = None;
                self.notes[index].dirty = true;
            }
        }
    }

    fn enqueue_drop_empty(&mut self, id: NoteId, cx: &mut Context<Launcher>) {
        self.pending_drops += 1;
        let rx = self.store.drop_empty_async(id);
        cx.spawn(async move |launcher, cx| {
            let result = rx.recv().await;
            let _ = launcher.update(cx, |this, cx| {
                let pad = &mut this.commands.note;
                pad.pending_drops = pad.pending_drops.saturating_sub(1);
                if let Ok(Err(err)) = result {
                    pad.error("Could not remove the empty note", err, cx);
                }
            });
        })
        .detach();
    }

    fn clear_save_error(&mut self, cx: &mut Context<Launcher>) {
        if self
            .status
            .as_deref()
            .is_some_and(|status| status.starts_with("Could not save the note"))
            && self.notes.iter().all(|note| !note.dirty)
        {
            self.status = None;
            cx.notify();
        }
    }

    pub fn leave(&mut self, cx: &mut Context<Launcher>) -> bool {
        self.timer = None;
        self.capture(cx);
        if let Some(index) = self.active
            && self.editor.input.read(cx).marked_range().is_none()
            && self.notes[index].text.trim().is_empty()
        {
            let id = self.notes[index].id;
            let text = self.notes[index].text.clone();
            match self.store.drop_if_empty_sync(id, &text) {
                Ok(true) => {
                    self.notes.remove(index);
                    self.active = None;
                    self.status = None;
                    self.editor.reset("", cx);
                    cx.notify();
                }
                Ok(false) => {}
                Err(err) => {
                    self.error("Could not remove the empty note", err, cx);
                    return false;
                }
            }
        }
        self.flush_and_save_all(cx)
    }

    fn flush_and_save_all(&mut self, cx: &mut Context<Launcher>) -> bool {
        if self.pending_drops > 0 || self.notes.iter().any(|note| note.pending_save.is_some()) {
            self.store.flush();
            for note in &mut self.notes {
                if let Some(rev) = note.pending_save.take()
                    && !self.store.is_persisted(note.id, rev)
                {
                    note.dirty = true;
                }
            }
        }
        let mut failed = None;
        for note in &mut self.notes {
            if !note.dirty {
                continue;
            }
            match self.store.save_sync(note.id, &note.text) {
                Ok(()) => {
                    note.dirty = false;
                    note.pending_save = None;
                }
                Err(err) => {
                    failed = Some(err);
                    break;
                }
            }
        }
        if let Some(err) = failed {
            self.error("Could not save the note", err, cx);
            return false;
        }
        self.clear_save_error(cx);
        true
    }

    fn error(&mut self, message: &str, err: std::io::Error, cx: &mut Context<Launcher>) {
        self.status = Some(format!("{message}."));
        eprintln!("Notes: {message}: {err}");
        cx.notify();
    }

    pub fn key(&mut self, ks: &Keystroke, cx: &mut Context<Launcher>) -> KeyOutcome {
        use KeyOutcome::{Consumed, Exit, Pass};
        if ks.key == "escape" {
            return Exit;
        }
        if ks.modifiers.control
            && !ks.modifiers.shift
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            match ks.key.as_str() {
                "t" => {
                    self.create("", false, cx);
                    return Consumed;
                }
                "delete" => {
                    self.ask_delete(cx);
                    return Consumed;
                }
                key => {
                    if let Ok(index @ 1..=storage::LIMIT) = key.parse::<usize>() {
                        self.switch(index - 1, cx);
                        return Consumed;
                    }
                }
            }
        }
        if self.active.is_none() || self.editor.key(ks, cx) {
            Consumed
        } else {
            Pass
        }
    }
}

pub fn panel(commands: &Commands, th: &Theme, cx: &mut Context<Launcher>) -> Div {
    let pad = &commands.note;
    let tabs = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(TAB_GAP))
        .children(pad.notes.iter().enumerate().map(|(index, note)| {
            let active = pad.active == Some(index);
            div()
                .id(("note-tab", index))
                .min_w_0()
                .max_w(px(TAB_MAX_WIDTH))
                .flex_shrink(1.0)
                .flex()
                .items_center()
                .gap(px(TAB_GAP))
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(th.chip_radius()))
                .text_color(if active { th.text } else { th.text_muted })
                .when(active, |el| el.bg(th.selection_fill))
                .hover(|style| style.bg(th.selection_fill).text_color(th.text))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.commands.note.switch(index, cx)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(title(&note.text).to_owned()),
                )
                .when(active, |tab| {
                    tab.child(
                        div()
                            .id("delete-note")
                            .w(px(th.font_size))
                            .flex_shrink_0()
                            .text_center()
                            .rounded(px(th.chip_radius()))
                            .text_color(th.text_muted)
                            .hover(|style| style.bg(th.control_fill).text_color(th.danger))
                            .tooltip(controls::tooltip("Delete note".into()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.commands.note.ask_delete(cx);
                            }))
                            .child("×"),
                    )
                })
        }))
        .when(pad.notes.len() < storage::LIMIT, |tabs| {
            tabs.child(
                button("new-note", "+", th)
                    .flex_shrink_0()
                    .text_color(th.accent)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.commands.note.create("", false, cx)),
                    ),
            )
        });
    let notice = pad
        .status
        .as_deref()
        .or_else(|| pad.limit_hint.as_ref().map(|_| LIMIT_MESSAGE))
        .map(|text| {
            div()
                .text_size(px(th.font_size - 1.0))
                .text_color(th.text_secondary)
                .child(text.to_owned())
        });
    div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .p(px(theme::CONTENT_PADDING))
        .gap(px(6.0))
        .child(tabs)
        .when(pad.active.is_some(), |el| el.child(pad.editor.render(th)))
        .when(pad.active.is_none(), |el| {
            el.child(
                div()
                    .flex_1()
                    .text_color(th.text_secondary)
                    .child("Create a note to start writing."),
            )
        })
        .children(notice.map(|el| el.flex_shrink_0()))
}

fn button(id: &'static str, label: &'static str, th: &Theme) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(th.chip_radius()))
        .hover(|style| style.bg(th.selection_fill))
        .cursor_pointer()
        .child(label)
}
