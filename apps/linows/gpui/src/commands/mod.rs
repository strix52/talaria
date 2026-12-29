//! The command screen (`/`): a sidebar of the catalog's commands beside the
//! active panel, in one framed card that takes the window while it is up.
//! This module is the frame, and each command is a file of its own beside
//! it; the ones not ported yet say so in place of their body.

mod calc;
mod clip;
mod note;
pub(crate) mod power;
mod shell;
mod speed;
mod sys;

use std::sync::Arc;

use gpui::{AnyElement, Context, Div, Entity, deferred, div, prelude::*, px, svg};

use crate::shortcuts::{self, Hint, HintItem};

use crate::launcher::Launcher;
use crate::modes::{COMMAND_ENTRIES, CommandEntry, REGULAR_COMMANDS};
use crate::search::{SearchInput, search_field};
use crate::theme::{self, LABEL_LINE_HEIGHT, Theme};

const SIDEBAR_W: f32 = 172.0;
const SIDEBAR_PADDING: f32 = theme::ROW_INSET;
const SIDEBAR_GAP: f32 = theme::ROW_SPACING;
const SIDEBAR_ROW_PADDING_X: f32 = theme::ROW_PADDING_X;
const SIDEBAR_ROW_PADDING_Y: f32 = 8.0;
const SIDEBAR_ROW_GAP: f32 = theme::SEARCH_GAP;
const SIDEBAR_ICON_BOX: f32 = 22.0;
const SIDEBAR_ICON: f32 = theme::SEARCH_ICON;
const LIVE_DOT: f32 = 6.0;
/// The rows' two lines sit tight, as the CSS sets them.
/// The input bar's inset equals the content inset below it, so a command's
/// bar and its output share edges.
const BAR_MARGIN_X: f32 = 18.0;
const BAR_MARGIN_TOP: f32 = 8.0;
const BAR_PADDING_X: f32 = 12.0;
const BAR_PADDING_Y: f32 = 10.0;
const BAR_GAP: f32 = 8.0;
const BAR_ICON: f32 = 14.0;
const PILL_PADDING_X: f32 = 8.0;
const PILL_PADDING_Y: f32 = 3.0;
const CONTENT_MARGIN: f32 = 8.0;
const CONTENT_PADDING: f32 = 10.0;
/// The feedback line every panel prints in: mono, four over the base size.
const FEEDBACK_SIZE_STEP: f32 = 4.0;
const FEEDBACK_LINE_HEIGHT: f32 = 1.5;
const PENDING_PANEL: &str = "arrives in a later PR";
/// The hover bubble a sidebar row carries, since the row truncates its
/// detail: the macOS `hoverBubble(width:trailing:)`, at a fixed spot right
/// of the row rather than under the pointer, and at once.
const BUBBLE_W: f32 = 240.0;
const BUBBLE_GAP: f32 = 8.0;
const BUBBLE_PADDING_X: f32 = 12.0;
const BUBBLE_PADDING_Y: f32 = 9.0;
const BUBBLE_LINE_HEIGHT: f32 = 1.35;

/// What each panel does on Enter, Up/Down and Escape, for the footer; the
/// keys are the catalog's, as bound now.
fn hint(id: &str) -> Arc<[HintItem]> {
    use shortcuts::Piece::{Id, Key};
    const SWITCH: shortcuts::Piece = Id(shortcuts::MOVE_ARROWS, "Switch");
    const BACK: shortcuts::Piece = Id(shortcuts::COMMAND_BACK, "Back");
    static SPEED: Hint = Hint::new(&[
        Id(shortcuts::SPEED_RERUN, "Rerun"),
        Id(shortcuts::SPEED_COPY, "Copy"),
        Id(shortcuts::SPEED_RESULT, "Result"),
        SWITCH,
        BACK,
    ]);
    static SYS: Hint = Hint::new(&[SWITCH, BACK]);
    static NOTE: Hint = Hint::new(&[
        Key("Ctrl+T", "New"),
        Key("Ctrl+1–5", "Switch"),
        Key("Ctrl+Delete", "Delete note"),
        BACK,
    ]);
    static CALC: Hint = Hint::new(&[Id(shortcuts::CALC_EVALUATE, "Evaluate"), SWITCH, BACK]);
    static SHELL: Hint = Hint::new(&[Key("Enter", "Run"), SWITCH, BACK]);
    static CLIP: Hint = Hint::new(&[
        Key("Enter", "Paste"),
        Id(shortcuts::PICK, "Mark"),
        Key("Ctrl+1–9", "Mark newest"),
        BACK,
    ]);
    match id {
        clip::ID => &CLIP,
        speed::ID => &SPEED,
        sys::ID => &SYS,
        note::ID => &NOTE,
        calc::ID => &CALC,
        _ => &SHELL,
    }
    .items()
}

/// What the screen did with a key.
#[derive(PartialEq, Eq)]
pub enum KeyOutcome {
    Consumed,
    /// Not the screen's: the field or the launcher may want it.
    Pass,
    /// Escape with nothing to dismiss: close the screen.
    Exit,
}

pub struct Commands {
    active: usize,
    last_regular: usize,
    /// The sidebar row under the pointer, whose bubble shows.
    hovered: Option<usize>,
    input: Entity<SearchInput>,
    pub(super) shell: shell::Shell,
    pub(super) calc: calc::Calc,
    pub(super) sys: sys::Sys,
    pub(super) speed: speed::Panel,
    pub(super) note: note::Pad,
    pub(super) clip: clip::Panel,
}

impl Commands {
    pub fn new(input: Entity<SearchInput>, cx: &mut Context<Launcher>) -> Self {
        Self {
            active: 0,
            last_regular: 0,
            hovered: None,
            input,
            shell: shell::Shell::default(),
            calc: calc::Calc::default(),
            sys: sys::Sys::default(),
            speed: speed::Panel::new(cx),
            note: note::Pad::new(cx),
            clip: clip::Panel::new(cx),
        }
    }

    pub fn entry(&self) -> &'static CommandEntry {
        &COMMAND_ENTRIES[self.active]
    }

    pub fn input(&self) -> &Entity<SearchInput> {
        &self.input
    }

    pub fn note_active(&self) -> bool {
        self.entry().id == note::ID
    }

    fn clip_active(&self) -> bool {
        self.entry().id == clip::ID
    }

    pub fn has_search_input(&self) -> bool {
        !matches!(self.entry().id, note::ID | speed::ID)
    }

    pub fn focus(&self, cx: &gpui::App) -> gpui::FocusHandle {
        match self.entry().id {
            note::ID => self.note.focus(cx),
            speed::ID => self.speed.focus.clone(),
            _ => self.input.read(cx).focus_handle.clone(),
        }
    }

    /// The command to restore after the launcher hides.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// The command that Ctrl+/ reopens.
    pub fn last_regular(&self) -> usize {
        self.last_regular
    }

    pub fn hint(&self) -> Arc<[HintItem]> {
        hint(self.entry().id)
    }

    /// Where the catalog puts `id`, if it names a command.
    pub fn index_of(id: &str) -> Option<usize> {
        COMMAND_ENTRIES.iter().position(|e| e.id == id)
    }

    /// Open on `index`, with `prefill` in the panel's box.
    pub fn enter(&mut self, index: usize, prefill: &str, cx: &mut Context<Launcher>) {
        self.active = index.min(COMMAND_ENTRIES.len() - 1);
        if self.note_active() {
            self.input.update(cx, |input, cx| input.clear(cx));
            self.note.enter(prefill, cx);
            cx.notify();
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_text(prefill, cx));
        if self.clip_active() {
            self.clip.enter(self.typed(cx), cx);
            cx.notify();
            return;
        }
        self.last_regular = self.active;
        self.enter_panel(cx);
    }

    /// The screen closed, or the panel changed: clear transient panel state
    /// while letting a running speed test finish in the background.
    pub fn exit(&mut self, cx: &mut Context<Launcher>) -> bool {
        self.speed.leave();
        self.clip.leave();
        !self.note_active() || self.note.leave(cx)
    }

    /// Switch to another regular command: Up/Down, Tab/Shift+Tab, Ctrl+digit,
    /// or a sidebar click.
    fn switch_to(&mut self, index: usize, cx: &mut Context<Launcher>) {
        if index == self.active || index >= REGULAR_COMMANDS.len() {
            return;
        }
        self.exit(cx);
        self.active = index;
        self.last_regular = index;
        self.input.update(cx, |input, cx| input.clear(cx));
        self.enter_panel(cx);
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Launcher>) {
        let next = step_index(self.active, delta, REGULAR_COMMANDS.len());
        self.switch_to(next, cx);
    }

    fn enter_panel(&mut self, cx: &mut Context<Launcher>) {
        match self.entry().id {
            shell::ID => self.shell.enter(),
            calc::ID => self.calc.enter(),
            sys::ID => self.sys.enter(cx),
            speed::ID => self.speed.enter(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Refresh what follows the box: the calculator preview, the clip list.
    pub fn input_changed(&mut self, cx: &mut Context<Launcher>) {
        if self.entry().id == calc::ID {
            let typed = self.typed(cx);
            self.calc.preview(&typed);
            cx.notify();
        } else if self.clip_active() {
            let typed = self.typed(cx);
            // Entering set the box and loaded for it already.
            if typed != self.clip.query() {
                self.clip.load(typed, cx);
            }
        }
    }

    /// What is typed in the panel's box.
    fn typed(&self, cx: &Context<Launcher>) -> String {
        self.input.read(cx).committed().trim().to_string()
    }

    /// The command screen's keys, before the launcher's own.
    pub fn handle_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Launcher>) -> KeyOutcome {
        if self.note_active() {
            return self.note.key(ks, cx);
        }
        if self.clip_active() {
            return self.clip.key(ks, cx);
        }
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        let plain = !ctrl && !shift && !ks.modifiers.alt && !ks.modifiers.platform;
        let key = ks.key.as_str();
        if key == "escape" {
            return KeyOutcome::Exit;
        }
        if plain && matches!(key, "up" | "down") {
            self.step(if key == "up" { -1 } else { 1 }, cx);
            return KeyOutcome::Consumed;
        }
        if key == "tab" {
            self.step(if shift { -1 } else { 1 }, cx);
            return KeyOutcome::Consumed;
        }
        if ctrl
            && !shift
            && let Some(digit) = key.chars().next().and_then(|c| c.to_digit(10))
            && (1..=REGULAR_COMMANDS.len() as u32).contains(&digit)
        {
            self.switch_to(digit as usize - 1, cx);
            return KeyOutcome::Consumed;
        }
        match self.entry().id {
            shell::ID if key == "enter" => {
                let command = self.typed(cx);
                self.shell.run(command, cx);
                KeyOutcome::Consumed
            }
            speed::ID => self.speed.key(ks, cx),
            calc::ID if key == "enter" => {
                let expr = self.typed(cx);
                self.calc.run(&expr, cx);
                KeyOutcome::Consumed
            }
            _ => KeyOutcome::Pass,
        }
    }

    /// The sidebar, the divider and the active panel, inside the card the
    /// launcher draws around them.
    pub fn render(&self, th: &Theme, cx: &mut Context<Launcher>) -> Div {
        if self.note_active() {
            return note::panel(self, th, cx);
        }
        if self.clip_active() {
            return clip::panel(self, th, cx);
        }
        let speed_running = self.speed.is_running(cx);
        let hover_fill = theme::veil(th.selection_fill, th.selection_fill.alpha * 0.55);
        let sidebar = div()
            .w(px(SIDEBAR_W))
            .flex_shrink_0()
            .p(px(SIDEBAR_PADDING))
            .flex()
            .flex_col()
            .gap(px(SIDEBAR_GAP))
            .children(REGULAR_COMMANDS.iter().enumerate().map(|(i, entry)| {
                let active = i == self.active;
                let running_dot = entry.id == speed::ID && speed_running;
                div()
                    .id(("cmd", i))
                    .relative()
                    .px(px(SIDEBAR_ROW_PADDING_X))
                    .py(px(SIDEBAR_ROW_PADDING_Y))
                    .rounded(px(th.control_radius()))
                    .when(active, |el| el.bg(th.selection_fill))
                    .when(!active, |el| el.hover(move |s| s.bg(hover_fill)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.commands.switch_to(i, cx)))
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        let commands = &mut this.commands;
                        if *hovered {
                            commands.hovered = Some(i);
                        } else if commands.hovered == Some(i) {
                            commands.hovered = None;
                        }
                        cx.notify();
                    }))
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(theme::SELECTION_BAR_W))
                                        .h(px(theme::SELECTION_BAR_H))
                                        .rounded(px(theme::SELECTION_BAR_W / 2.0))
                                        .bg(th.selection_mark),
                                ),
                        )
                    })
                    .when(self.hovered == Some(i), |el| {
                        el.child(bubble(entry.detail, th))
                    })
                    .flex()
                    .items_center()
                    .gap(px(SIDEBAR_ROW_GAP))
                    .child(
                        div()
                            .size(px(SIDEBAR_ICON_BOX))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path(entry.glyph)
                                    .size(px(SIDEBAR_ICON))
                                    .text_color(if active { th.accent } else { th.text_muted }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(th.font_size - 1.0))
                                    .line_height(px((th.font_size - 1.0) * LABEL_LINE_HEIGHT))
                                    .text_color(if active { th.text } else { th.text_secondary })
                                    .whitespace_nowrap()
                                    .child(crate::modes::command_label(entry.id)),
                            )
                            .child(
                                div()
                                    .text_size(px(th.font_size - 2.0))
                                    .line_height(px((th.font_size - 2.0) * LABEL_LINE_HEIGHT))
                                    .text_color(if active {
                                        th.text_secondary
                                    } else {
                                        th.text_muted
                                    })
                                    .truncate()
                                    .child(entry.detail),
                            ),
                    )
                    .when(running_dot, |el| {
                        el.child(
                            div()
                                .size(px(LIVE_DOT))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(th.accent),
                        )
                    })
            }));
        let divider = div().w(px(1.0)).flex_shrink_0().bg(th.border);
        let panel: AnyElement = match self.entry().id {
            shell::ID => shell::panel(self, th).into_any_element(),
            calc::ID => calc::panel(self, th).into_any_element(),
            sys::ID => sys::panel(self, th).into_any_element(),
            speed::ID => speed::panel(self, th, cx).into_any_element(),
            _ => self.pending_panel(th).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .child(sidebar)
            .child(divider)
            .child(div().flex_1().min_w_0().flex().flex_col().child(panel))
    }

    /// The box every panel with input has: the command's glyph, the field,
    /// the `/name` pill.
    fn input_bar(&self, placeholder: &'static str, th: &Theme) -> Div {
        self.bar(th)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(th.mono_family.clone())
                    .child(search_field(self.input.clone(), placeholder)),
            )
            .child(self.pill(th))
    }

    /// The bar's frame: glyph first, the rest is the panel's.
    fn bar(&self, th: &Theme) -> Div {
        div()
            .mt(px(BAR_MARGIN_TOP))
            .mx(px(BAR_MARGIN_X))
            .px(px(BAR_PADDING_X))
            .py(px(BAR_PADDING_Y))
            .rounded(px(th.bar_radius()))
            .bg(th.control_fill)
            .flex()
            .items_center()
            .gap(px(BAR_GAP))
            .child(
                svg()
                    .path(self.entry().glyph)
                    .size(px(BAR_ICON))
                    .text_color(th.accent),
            )
    }

    fn pill(&self, th: &Theme) -> Div {
        div()
            .flex_shrink_0()
            .px(px(PILL_PADDING_X))
            .py(px(PILL_PADDING_Y))
            .rounded_full()
            .bg(th.selection_fill)
            .font_family(th.mono_family.clone())
            .text_size(px(th.font_size - 1.0))
            .child(crate::modes::command_label(self.entry().id))
    }

    /// Where a panel's output goes, under its bar.
    fn content(&self) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .mx(px(CONTENT_MARGIN))
            .mb(px(CONTENT_MARGIN))
            .p(px(CONTENT_PADDING))
            .flex()
            .flex_col()
    }

    /// The feedback line's type.
    fn feedback(&self, th: &Theme) -> Div {
        let size = th.font_size + FEEDBACK_SIZE_STEP;
        div()
            .font_family(th.mono_family.clone())
            .text_size(px(size))
            .line_height(px(size * FEEDBACK_LINE_HEIGHT))
    }

    /// A command whose panel is still to come, in its own PR.
    fn pending_panel(&self, th: &Theme) -> Div {
        let entry = self.entry();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                self.bar(th)
                    .child(
                        div()
                            .flex_1()
                            .text_color(th.text_secondary)
                            .child(entry.detail),
                    )
                    .child(self.pill(th)),
            )
            .child(
                self.content()
                    .child(div().text_color(th.text_muted).child(format!(
                        "{} {PENDING_PANEL}",
                        crate::modes::command_label(entry.id)
                    ))),
            )
    }
}

/// A row's full detail, trailing the row and centred on it. Deferred, so it
/// paints over the panel beside the sidebar.
fn bubble(text: &'static str, th: &Theme) -> impl IntoElement {
    let row_w = SIDEBAR_W - 2.0 * SIDEBAR_PADDING;
    deferred(
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(row_w + BUBBLE_GAP))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(BUBBLE_W))
                    .px(px(BUBBLE_PADDING_X))
                    .py(px(BUBBLE_PADDING_Y))
                    .rounded(px(th.chip_radius()))
                    .bg(th.card_face())
                    .border(px(1.0))
                    .border_color(th.border)
                    .shadow(th.card_shadow())
                    .text_size(px(th.font_size - 2.0))
                    .line_height(px((th.font_size - 2.0) * BUBBLE_LINE_HEIGHT))
                    .text_color(th.text)
                    .child(text),
            ),
    )
}

fn step_index(current: usize, delta: isize, count: usize) -> usize {
    (current as isize + delta).rem_euclid(count as isize) as usize
}

/// Stop background command workers when the process exits.
pub fn shutdown(cx: &mut gpui::App) {
    speed::shutdown(cx);
}

/// `:cmd <args>`: the inline trigger. Bare `:calc` keeps the menu open; only
/// whitespace after a known id flips into its panel.
pub fn inline_command(query: &str) -> Option<(usize, &str)> {
    let rest = query.strip_prefix(':')?;
    let space = rest.find(char::is_whitespace)?;
    let index = Commands::index_of(&rest[..space].to_lowercase())?;
    let args = rest[space..].trim_start();
    let entry = &COMMAND_ENTRIES[index];
    if entry.power.is_some() || (entry.id == note::ID && args.is_empty()) {
        return None;
    }
    Some((index, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_commands_need_a_space() {
        assert_eq!(inline_command(":calc"), None);
        assert_eq!(inline_command(":calc 2+2"), Some((0, "2+2")));
        assert_eq!(
            inline_command(":shell  ls -la"),
            Commands::index_of(shell::ID).map(|index| (index, "ls -la"))
        );
        assert_eq!(inline_command(":nope x"), None);
        assert_eq!(inline_command(":note "), None);
        assert_eq!(
            inline_command(":note first line"),
            Commands::index_of(note::ID).map(|index| (index, "first line"))
        );
        assert_eq!(inline_command("calc 2"), None);
    }

    #[test]
    fn every_command_has_a_hint() {
        let has_key = |id: &str, wanted: &str| {
            hint(id)
                .iter()
                .any(|item| matches!(item, HintItem::Action { key, .. } if key.as_ref() == wanted))
        };
        for entry in COMMAND_ENTRIES.iter().filter(|entry| entry.power.is_none()) {
            assert!(has_key(entry.id, "Esc"), "{}", entry.id);
        }
        for entry in REGULAR_COMMANDS {
            assert!(has_key(entry.id, "Up / Down"), "{}", entry.id);
        }
    }

    #[test]
    fn sidebar_stepping_wraps_around() {
        let count = REGULAR_COMMANDS.len();
        assert_eq!(step_index(0, 1, count), 1);
        assert_eq!(step_index(0, -1, count), count - 1);
        assert_eq!(step_index(count - 1, 1, count), 0);
        assert_eq!(step_index(1, 1, count), 2);
        assert_eq!(step_index(1, -1, count), 0);
    }

    #[test]
    fn the_panel_ids_are_in_the_catalog() {
        assert_eq!(COMMAND_ENTRIES[REGULAR_COMMANDS.len()].id, note::ID);
        for id in [shell::ID, calc::ID, sys::ID, speed::ID, note::ID, clip::ID] {
            assert!(Commands::index_of(id).is_some(), "{id}");
        }
    }
}
