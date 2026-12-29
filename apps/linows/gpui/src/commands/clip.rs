//! `:clip`: what was copied lately, newest first. Marked clips paste together
//! in the order they were copied, so a run of screenshots goes into a chat box
//! in one step.

use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, ObjectFit, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, div, img, prelude::*, px, svg, uniform_list,
};
use linows_backend::clipboard_history::{self as history, Clip, ClipKind, ImagesAs, KEEP_DAYS};

use super::{Commands, KeyOutcome};
use crate::banner::{self, Tone};
use crate::bindings::{self, Scope};
use crate::confirm::Confirm;
use crate::imagecache::PreviewImages;
use crate::launcher::Launcher;
use crate::search::search_field;
use crate::theme::{self, Theme};
use crate::{bg, clipwrite, controls, glyphs, shortcuts};

pub const ID: &str = "clip";

const PLACEHOLDER: &str = "Search copied text";
/// Every image the store keeps, and more text than anyone scrolls through.
const LIST_LIMIT: usize = 500;
const POLL: Duration = Duration::from_millis(250);
const ROW_H: f32 = theme::ROW_HEIGHT;
const THUMB_W: f32 = 44.0;
const THUMB_H: f32 = 28.0;
const ROW_GAP: f32 = 10.0;
const MARK_SIZE: f32 = 18.0;
/// A card's height of thumbnails and a little scrolling.
const THUMBS_KEPT: usize = 40;
const PREVIEWS_KEPT: usize = 2;
const TITLE_CHARS: usize = 120;
/// The button marks this many; Ctrl+digit marks any other number.
const QUICK_MARK: usize = 3;

pub struct Panel {
    clips: Vec<Clip>,
    selected: Option<i64>,
    marks: Marks,
    /// The query the list on screen answers.
    query: String,
    loaded: bool,
    /// Bumped per load, so a slow answer never replaces a newer one.
    request: u64,
    seen: u64,
    scroll: UniformListScrollHandle,
    thumbs: Entity<PreviewImages>,
    previews: Entity<PreviewImages>,
    /// Watches for new clips while the screen is up.
    poll: Option<Task<()>>,
}

impl Panel {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            clips: Vec::new(),
            selected: None,
            marks: Marks::default(),
            query: String::new(),
            loaded: false,
            request: 0,
            seen: 0,
            scroll: UniformListScrollHandle::new(),
            thumbs: cx.new(|cx| PreviewImages::with_capacity(THUMBS_KEPT, cx)),
            previews: cx.new(|cx| PreviewImages::with_capacity(PREVIEWS_KEPT, cx)),
            poll: None,
        }
    }

    pub fn enter(&mut self, query: String, cx: &mut Context<Launcher>) {
        self.leave();
        self.load(query, cx);
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update(cx, |this, cx| {
                    let clip = &mut this.commands.clip;
                    if clip.seen != history::generation() {
                        clip.load(clip.query.clone(), cx);
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    pub fn leave(&mut self) {
        self.poll = None;
        // An answer still on its way belongs to the screen that closed.
        self.request += 1;
        self.clips.clear();
        self.selected = None;
        self.marks = Marks::default();
        self.loaded = false;
    }

    pub fn load(&mut self, query: String, cx: &mut Context<Launcher>) {
        let new_query = query != self.query;
        self.query = query.clone();
        self.request += 1;
        let request = self.request;
        // Read before the list, so a clip that lands in between loads again.
        self.seen = history::generation();
        bg::fetch(
            cx,
            move || history::list(&query, LIST_LIMIT),
            move |this, answer, cx| {
                let clip = &mut this.commands.clip;
                if clip.request != request {
                    return;
                }
                match answer {
                    Ok(clips) => clip.set_clips(clips, new_query),
                    Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
                }
            },
        );
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    fn set_clips(&mut self, clips: Vec<Clip>, new_query: bool) {
        let before = self.index();
        self.clips = clips;
        self.loaded = true;
        if self.query.is_empty() {
            self.marks.keep(&self.ids());
        }
        if new_query || self.index().is_none() {
            // A deleted row hands the selection to the one that took its place.
            let at = if new_query { 0 } else { before.unwrap_or(0) };
            self.select(at.min(self.clips.len().saturating_sub(1)));
        }
    }

    fn ids(&self) -> Vec<i64> {
        self.clips.iter().map(|clip| clip.id).collect()
    }

    fn index(&self) -> Option<usize> {
        let id = self.selected?;
        self.clips.iter().position(|clip| clip.id == id)
    }

    fn select(&mut self, index: usize) {
        self.selected = self.clips.get(index).map(|clip| clip.id);
        self.scroll.scroll_to_item(index, ScrollStrategy::Top);
    }

    fn step(&mut self, delta: isize, extend: bool) {
        let Some(at) = self.index() else {
            return;
        };
        let last = self.clips.len() - 1;
        let next = at.saturating_add_signed(delta).min(last);
        if extend {
            self.marks.extend(&self.ids(), at, next);
        } else {
            self.marks.anchor = None;
        }
        self.select(next);
    }

    /// The marked clips, or the selected one when none is marked.
    fn targets(&self) -> Vec<i64> {
        if self.marks.ids.is_empty() {
            self.selected.into_iter().collect()
        } else {
            self.marks.in_order()
        }
    }

    fn mark_newest_images(&mut self, count: usize) {
        self.marks = Marks::default();
        self.marks.ids = newest_images(&self.clips, count);
        if let Some(first) = self
            .clips
            .iter()
            .position(|c| self.marks.ids.contains(&c.id))
        {
            self.select(first);
        }
    }

    pub fn key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Launcher>) -> KeyOutcome {
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        let key = ks.key.as_str();
        if key == "escape" {
            if self.marks.ids.is_empty() {
                return KeyOutcome::Exit;
            }
            self.marks = Marks::default();
            cx.notify();
            return KeyOutcome::Consumed;
        }
        if !history::enabled() {
            if key == "enter" {
                self.turn_on(cx);
                return KeyOutcome::Consumed;
            }
            return KeyOutcome::Pass;
        }
        match key {
            "up" => self.step(-1, shift),
            "down" => self.step(1, shift),
            "tab" => self.step(if shift { -1 } else { 1 }, false),
            "enter" if !ctrl && !shift => self.paste(ImagesAs::Files, cx),
            "i" if ctrl && shift => self.paste(ImagesAs::Pictures, cx),
            "s" if ctrl && !shift => history::set_paused(!history::paused()),
            "delete" if ctrl && shift => self.ask_clear(cx),
            "delete" if ctrl => self.delete(cx),
            _ if ctrl && !shift && matches!(key.parse(), Ok(1..=9usize)) => {
                self.mark_newest_images(key.parse().unwrap_or(1));
            }
            _ => match bindings::get().hit(ks, Scope::Launcher) {
                Some(shortcuts::PASTE) => self.paste(ImagesAs::Files, cx),
                Some(shortcuts::PICK) => {
                    if let Some(id) = self.selected {
                        self.marks.toggle(id);
                    }
                }
                Some(shortcuts::CLEAR_PICKS) => self.marks = Marks::default(),
                Some(shortcuts::COPY) => self.copy(cx),
                _ => return KeyOutcome::Pass,
            },
        }
        cx.notify();
        KeyOutcome::Consumed
    }

    fn turn_on(&mut self, cx: &mut Context<Launcher>) {
        bg::fetch(
            cx,
            || history::set_enabled(true),
            |this, answer, cx| {
                if let Err(err) = answer {
                    this.banner.show(err, Tone::Error, banner::MEDIUM, cx);
                }
            },
        );
    }

    /// The first paste goes on the clipboard while the window is still up, so
    /// a failure has somewhere to show.
    fn paste(&mut self, images: ImagesAs, cx: &mut Context<Launcher>) {
        let ids = self.targets();
        if ids.is_empty() {
            return;
        }
        bg::fetch(
            cx,
            move || {
                let steps = history::steps(&ids, images)?;
                let first = steps[0].clone();
                clipwrite::ordered(Box::new(move || history::place(&first)))()?;
                Ok(steps)
            },
            |this, answer: Result<_, String>, cx| match answer {
                Ok(steps) => this.paste_clips(steps, cx),
                Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
            },
        );
    }

    fn copy(&mut self, cx: &mut Context<Launcher>) {
        let ids = self.targets();
        if ids.is_empty() {
            return;
        }
        // One image is a picture anywhere; several only fit as files.
        let images = if ids.len() == 1 {
            ImagesAs::Pictures
        } else {
            ImagesAs::Files
        };
        let count = ids.len();
        let write = clipwrite::ordered(Box::new(move || {
            match history::steps(&ids, images)?.as_slice() {
                [only] => history::place(only),
                _ => Err("Text and images cannot be copied together. Paste them instead.".into()),
            }
        }));
        bg::fetch(cx, write, move |this, answer, cx| match answer {
            Ok(()) => {
                let text = if count == 1 {
                    "Copied".to_owned()
                } else {
                    format!("Copied {count} clips")
                };
                this.banner.show(text, Tone::Info, banner::MEDIUM, cx);
            }
            Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
        });
    }

    fn delete(&mut self, cx: &mut Context<Launcher>) {
        let ids = self.targets();
        self.marks = Marks::default();
        change(cx, move || history::delete(&ids));
    }

    fn ask_clear(&mut self, cx: &mut Context<Launcher>) {
        let launcher = cx.entity();
        // Deferred: the launcher is mid-update while this screen runs.
        cx.defer(move |cx| {
            launcher.update(cx, |this, cx| {
                this.ask(
                    Confirm {
                        title: "Delete the whole clipboard history?".into(),
                        detail: "Every kept text and image".into(),
                        glyph: Some(glyphs::TRASH),
                        on_yes: Some(Box::new(|_, cx| change(cx, history::clear))),
                    },
                    cx,
                );
            });
        });
    }

    fn click(&mut self, id: i64, event: &ClickEvent, cx: &mut Context<Launcher>) {
        let ids = self.ids();
        let Some(at) = ids.iter().position(|other| *other == id) else {
            return;
        };
        let modifiers = event.modifiers();
        if modifiers.control {
            self.marks.toggle(id);
        } else if modifiers.shift {
            let from = self.index().unwrap_or(at);
            self.marks.extend(&ids, from, at);
        } else {
            self.marks.anchor = None;
        }
        // Not `select`: scrolling a row that is under the pointer moves it away.
        self.selected = Some(id);
        if event.click_count() == 2 && !modifiers.control && !modifiers.shift {
            self.paste(ImagesAs::Files, cx);
        }
        cx.notify();
    }

    fn row(&self, index: usize, now: i64, th: &Theme, cx: &mut Context<Launcher>) -> AnyElement {
        let Some(clip) = self.clips.get(index) else {
            return div().h(px(ROW_H)).into_any_element();
        };
        let id = clip.id;
        let selected = self.selected == Some(id);
        let hover = theme::veil(th.selection_fill, th.selection_fill.alpha * 0.55);
        let lead = div()
            .w(px(THUMB_W))
            .h(px(THUMB_H))
            .flex_shrink_0()
            .rounded(px(th.chip_radius()))
            .overflow_hidden()
            .bg(th.control_fill)
            .flex()
            .items_center()
            .justify_center()
            .child(match clip.kind {
                ClipKind::Image => img(clip.thumb())
                    .image_cache(&self.thumbs)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                ClipKind::Text => svg()
                    .path(glyphs::CLIPBOARD)
                    .size(px(theme::SEARCH_ICON))
                    .text_color(th.text_muted)
                    .into_any_element(),
            });
        let copied = age(clip.copied_at_unix_s, now);
        // The number is the clip's turn in the paste.
        let mark = self.marks.turn(id).map(|turn| {
            div()
                .min_w(px(MARK_SIZE))
                .h(px(MARK_SIZE))
                .px(px(4.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(th.accent)
                .text_color(th.on_accent)
                .text_size(px(th.font_size - 3.0))
                .child(turn.to_string())
        });
        div()
            .id(("clip", id as u64))
            .h(px(ROW_H))
            .w_full()
            .px(px(theme::ROW_PADDING_X))
            .rounded(px(th.control_radius()))
            .when(selected, |el| el.bg(th.selection_fill))
            .when(!selected, |el| el.hover(move |s| s.bg(hover)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event, _, cx| {
                this.commands.clip.click(id, event, cx);
            }))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(th.font_size - 1.0))
                    .text_color(th.text)
                    .child(one_line(&clip.text)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(th.font_size - 3.0))
                    .text_color(th.text_muted)
                    .child(copied),
            )
            .children(mark)
            .into_any_element()
    }

    fn preview(&self, th: &Theme) -> AnyElement {
        let Some(clip) = self.index().map(|at| &self.clips[at]) else {
            return div().into_any_element();
        };
        match clip.kind {
            ClipKind::Image => img(clip.preview())
                .image_cache(&self.previews)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            ClipKind::Text => div()
                // Keyed by clip, so each one starts at its top.
                .id(("clip-text", clip.id as u64))
                .size_full()
                .overflow_y_scroll()
                .font_family(th.mono_family.clone())
                .text_size(px(th.font_size - 2.0))
                .text_color(th.text_secondary)
                .child(SharedString::from(clip.text.clone()))
                .into_any_element(),
        }
    }

    fn status(&self) -> String {
        let marked = self.marks.ids.len();
        if marked > 0 {
            return format!("{marked} marked, pasted oldest first");
        }
        if history::paused() {
            return "Paused: new copies are not kept".into();
        }
        let count = match self.clips.len() {
            1 => "1 clip".to_owned(),
            LIST_LIMIT.. => format!("Newest {LIST_LIMIT} clips"),
            count => format!("{count} clips"),
        };
        match self.index().and_then(|at| self.clips[at].app.as_ref()) {
            Some(app) => format!("{count} \u{2022} from {app}"),
            None => count,
        }
    }

    fn toolbar(&self, th: &Theme, cx: &mut Context<Launcher>) -> Div {
        let pause = if history::paused() { "Resume" } else { "Pause" };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(th.font_size - 2.0))
                    .text_color(th.text_secondary)
                    .child(self.status()),
            )
            .child(
                controls::button("clip-newest", format!("Mark last {QUICK_MARK} images"), th)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commands.clip.mark_newest_images(QUICK_MARK);
                        cx.notify();
                    })),
            )
            .child(
                controls::button("clip-pause", pause, th).on_click(cx.listener(|_, _, _, cx| {
                    history::set_paused(!history::paused());
                    cx.notify();
                })),
            )
            .child(
                controls::button("clip-clear", "Clear all", th)
                    .on_click(cx.listener(|this, _, _, cx| this.commands.clip.ask_clear(cx))),
            )
    }
}

/// A change to the store. The poll shows its effect.
fn change(cx: &mut Context<Launcher>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
    bg::fetch(cx, work, |this, answer, cx| {
        if let Err(err) = answer {
            this.banner.show(err, Tone::Error, banner::MEDIUM, cx);
        }
    });
}

pub fn panel(commands: &Commands, th: &Theme, cx: &mut Context<Launcher>) -> Div {
    let clip = &commands.clip;
    let bar = commands
        .bar(th)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(search_field(commands.input.clone(), PLACEHOLDER)),
        )
        .child(commands.pill(th));
    // The card is short, so the list takes the space under it too.
    let body = commands.content().gap(px(8.0)).pb(px(0.0));
    let body = if !history::enabled() {
        body.child(turned_off(th, cx))
    } else if clip.clips.is_empty() {
        let text = match (clip.loaded, clip.query.is_empty()) {
            (false, _) => "",
            (true, true) => "Nothing copied yet. Copy some text or take a screenshot.",
            (true, false) => "No copied text matches.",
        };
        body.child(clip.toolbar(th, cx))
            .child(div().text_color(th.text_muted).child(text))
    } else {
        let launcher = cx.entity();
        let row_theme = th.clone();
        let now = now_unix_s();
        let list = uniform_list("clips", clip.clips.len(), move |range, _, cx| {
            launcher.update(cx, |this, cx| {
                range
                    .map(|i| this.commands.clip.row(i, now, &row_theme, cx))
                    .collect()
            })
        })
        .track_scroll(&clip.scroll)
        .size_full();
        body.child(clip.toolbar(th, cx)).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(10.0))
                .child(div().flex_1().min_w_0().h_full().child(list))
                .child(div().w(px(1.0)).flex_shrink_0().bg(th.border))
                .child(div().flex_1().min_w_0().h_full().child(clip.preview(th))),
        )
    };
    div().size_full().flex().flex_col().child(bar).child(body)
}

fn turned_off(th: &Theme, cx: &mut Context<Launcher>) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(10.0))
        .child(div().text_color(th.text).child("Clipboard history is off."))
        .child(
            div()
                .text_size(px(th.font_size - 1.0))
                .text_color(th.text_secondary)
                .child(format!(
                    "When it is on, Talaria keeps the text and images you copy for {KEEP_DAYS} \
                     days. They stay on this PC and are not encrypted. Copies that a password \
                     manager marks as private are skipped."
                )),
        )
        .child(
            controls::button("clip-on", "Turn on (Enter)", th)
                .on_click(cx.listener(|this, _, _, cx| this.commands.clip.turn_on(cx))),
        )
}

#[derive(Default)]
struct Marks {
    ids: HashSet<i64>,
    /// Where a Shift run began, and what was marked before it.
    anchor: Option<(i64, HashSet<i64>)>,
}

impl Marks {
    fn toggle(&mut self, id: i64) {
        self.anchor = None;
        if !self.ids.remove(&id) {
            self.ids.insert(id);
        }
    }

    /// Marks from the run's start to `to`. Going back unmarks again.
    fn extend(&mut self, list: &[i64], from: usize, to: usize) {
        let (start, before) = self
            .anchor
            .get_or_insert_with(|| (list[from], self.ids.clone()));
        let start = list.iter().position(|id| id == start).unwrap_or(from);
        self.ids = before.clone();
        self.ids.extend(&list[start.min(to)..=start.max(to)]);
    }

    fn keep(&mut self, list: &[i64]) {
        self.ids.retain(|id| list.contains(id));
    }

    /// Ids only grow, so this is the order the clips were copied in.
    fn in_order(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.ids.iter().copied().collect();
        ids.sort_unstable();
        ids
    }

    fn turn(&self, id: i64) -> Option<usize> {
        self.ids
            .contains(&id)
            .then(|| self.ids.iter().filter(|other| **other <= id).count())
    }
}

/// `clips` is newest first.
fn newest_images(clips: &[Clip], count: usize) -> HashSet<i64> {
    clips
        .iter()
        .filter(|clip| clip.kind == ClipKind::Image)
        .take(count)
        .map(|clip| clip.id)
        .collect()
}

fn one_line(text: &str) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() >= TITLE_CHARS {
            break;
        }
    }
    line.chars().take(TITLE_CHARS).collect()
}

fn now_unix_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

fn age(then: i64, now: i64) -> String {
    let minutes = (now - then).max(0) / 60;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "1 day ago".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_run_grows_and_shrinks_around_its_start() {
        let list = [9, 8, 7, 6];
        let mut marks = Marks::default();
        marks.toggle(6);
        marks.extend(&list, 0, 1);
        marks.extend(&list, 1, 2);
        assert_eq!(marks.in_order(), [6, 7, 8, 9]);
        marks.extend(&list, 2, 1);
        assert_eq!(marks.in_order(), [6, 8, 9]);
    }

    #[test]
    fn marks_number_the_oldest_copy_first() {
        let mut marks = Marks::default();
        for id in [30, 10, 20] {
            marks.toggle(id);
        }
        assert_eq!(marks.turn(10), Some(1));
        assert_eq!(marks.turn(30), Some(3));
        assert_eq!(marks.turn(40), None);
        marks.keep(&[30, 20]);
        assert_eq!(marks.in_order(), [20, 30]);
    }

    #[test]
    fn titles_fit_one_line() {
        assert_eq!(one_line("  a\n\tb  c "), "a b c");
        assert_eq!(one_line(&"é".repeat(500)).chars().count(), TITLE_CHARS);
    }

    #[test]
    fn ages_read_naturally() {
        for (seconds, label) in [
            (-5, "just now"),
            (59, "just now"),
            (60, "1 min ago"),
            (3_600, "1 h ago"),
            (86_400, "1 day ago"),
            (172_800, "2 days ago"),
        ] {
            assert_eq!(age(1_000_000, 1_000_000 + seconds), label);
        }
    }
}
