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
use storage::{NoteId, Store, normalize, title};

pub const ID: &str = "note";
const SAVE_DELAY: Duration = Duration::from_millis(400);
const LIMIT_HINT_DURATION: Duration = Duration::from_secs(3);
const TAB_MAX_WIDTH: f32 = 112.0;
const TAB_GAP: f32 = 4.0;
const LIMIT_MESSAGE: &str = "5 notes is the limit. Delete one to make room.";

pub struct Pad {
    store: Store,
    editor: Editor,
    notes: Vec<(NoteId, String)>,
    active: Option<usize>,
    dirty: bool,
    timer: Option<Task<()>>,
    status: Option<String>,
    limit_hint: Option<Task<()>>,
}

impl Pad {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        let input = input_for(cx);
        cx.observe(&input, |this, _, cx| this.commands.note.input_changed(cx))
            .detach();
        Self {
            store: Store::new(&linows_backend::startup::data_dir()),
            editor: Editor::new(input),
            notes: Vec::new(),
            active: None,
            dirty: false,
            timer: None,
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
        let previous = self.active.map(|index| self.notes[index].0);
        match self.store.list() {
            Ok(notes) => {
                self.notes = notes;
                self.active = None;
                if let Some(index) = self
                    .notes
                    .iter()
                    .position(|(id, _)| Some(*id) == previous)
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
        self.editor.reset(&self.notes[index].1, cx);
        cx.notify();
    }

    fn switch(&mut self, index: usize, cx: &mut Context<Launcher>) {
        let Some(&(id, _)) = self.notes.get(index) else {
            return;
        };
        if self.active == Some(index) || !self.leave(cx) {
            return;
        }
        self.status = None;
        self.limit_hint = None;
        if let Some(index) = self.notes.iter().position(|(other, _)| *other == id) {
            self.open(index, cx);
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
                let index = self.notes.partition_point(|(other, _)| other < &id);
                self.notes.insert(index, (id, text.to_owned()));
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
                self.capture(cx);
                if self.save(cx) {
                    self.status = None;
                }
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
        let (id, text) = self.notes[index].clone();
        let name = title(&text).to_owned();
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
        let Some(index) = self.notes.iter().position(|(other, _)| *other == id) else {
            return;
        };
        match self.store.delete(id) {
            Ok(()) => {
                let was_active = self.active == Some(index);
                self.notes.remove(index);
                if was_active {
                    self.timer = None;
                    self.dirty = false;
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
        if input.marked_range().is_some() || input.text() == self.notes[index].1 {
            return false;
        }
        self.notes[index].1 = input.text().to_owned();
        self.dirty = true;
        true
    }

    fn input_changed(&mut self, cx: &mut Context<Launcher>) {
        if self.capture(cx) {
            self.timer = Some(cx.spawn(async move |launcher, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                let _ = launcher.update(cx, |this, cx| this.commands.note.save(cx));
            }));
        }
    }

    pub fn leave(&mut self, cx: &mut Context<Launcher>) -> bool {
        self.timer = None;
        self.capture(cx);
        if let Some(index) = self.active
            && self.editor.input.read(cx).marked_range().is_none()
        {
            let (id, text) = &self.notes[index];
            match self.store.drop_if_empty(*id, text) {
                Ok(true) => {
                    self.notes.remove(index);
                    self.active = None;
                    self.dirty = false;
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
        self.save(cx)
    }

    fn save(&mut self, cx: &mut Context<Launcher>) -> bool {
        if self.dirty
            && let Some(index) = self.active
        {
            let (id, text) = &self.notes[index];
            if let Err(err) = self.store.save(*id, text) {
                self.error("Could not save the note", err, cx);
                return false;
            }
            self.dirty = false;
            if self
                .status
                .as_deref()
                .is_some_and(|status| status.starts_with("Could not save the note"))
            {
                self.status = None;
                cx.notify();
            }
        }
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
        .children(pad.notes.iter().enumerate().map(|(index, (_, text))| {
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
                .child(div().min_w_0().truncate().child(title(text).to_owned()))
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
