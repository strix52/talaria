//! Search, results, and the launcher screens.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClipboardItem, Context, Deferred, Div,
    Entity, KeyDownEvent, ModifiersChangedEvent, PaintQuad, Pixels, Render, ScrollStrategy,
    SharedString, Task, Transition, TransitionState, UniformListScrollHandle, Window, canvas,
    deferred, div, point, prelude::*, px, size, svg, uniform_list,
};
use linows_backend::health::HealthIssue;
use linows_backend::host::LauncherWindow;
use linows_backend::look_engine::bar_slot;
use linows_backend::search as engine;
use linows_backend::{
    clipboard_history, clipboard_write, config, files, launch, paste, sources, tools, trash, weburl,
};

use crate::actions::{self, ActionId, Menu};
use crate::banner::{self, Banner, Message, Tone};
use crate::barslot::{self, Bar, PinChange};
use crate::bg;
use crate::bgimage::{self, Backdrop};
use crate::bindings::{self, Scope};
use crate::blocks;
use crate::commands::{self, Commands, KeyOutcome};
use crate::config_list;
use crate::confirm::{CONFIRM_FALLBACK, Confirm, OnYes};
use crate::glyphs;
use crate::help::Help;
use crate::icons::IconStore;
use crate::imagecache::PreviewImages;
use crate::levels::{self, Levels};
use crate::modes::Mode;
use crate::motion;
use crate::picked::{self, Picked};
use crate::query;
use crate::rowicon::{self, IconStyle};
use crate::rows::{Open, Row};
use crate::search::{Changed, SearchInput, input_for, search_field};
use crate::settings::{self, Settings};
use crate::shortcuts::{self, Hint, HintItem, Piece};
use crate::theme::{self, Theme};
use crate::update::Update;
use crate::{Shell, clipwrite, fonts, health, state as app_state};

static HINT_EMPTY: Hint = Hint::new(&[
    Piece::Text("No match"),
    Piece::Id(shortcuts::WEB_SEARCH, "Search the web"),
]);
/// How long a keystroke waits for the next before the query runs; the
/// webview uses the same.
const COPY_FAILED: &str = "Copy failed";
const PICKS_MISSING: &str = "picked item(s) no longer exist, refreshing index";
const NOT_RUN: &str = "not run, you moved on";
const NOT_ELEVATABLE: &str = "Only apps or scripts can run as administrator";
/// Told to run, not reported on yet.
const VERB_STARTED: &str = "started";
const VERB_FAILED: &str = "failed";
/// The number keys a digit chord answers to, for pinned apps.
const DIGIT_KEYS: std::ops::RangeInclusive<u8> = 1..=9;
/// How often a shown launcher checks that it still owns the foreground.
const BLUR_POLL: std::time::Duration = std::time::Duration::from_millis(120);

#[derive(Default)]
struct SourcesReload {
    running: bool,
    again: bool,
}

/// Tracks whether `Launcher::rows` belong to the current query or level.
/// A background index refresh bumps `search_version` without bumping
/// `query_version`, so current rows stay actionable while it re-queries.
#[derive(Default)]
struct QueryFreshness {
    search_version: u64,
    query_version: u64,
    rows_query_version: u64,
}

impl QueryFreshness {
    fn begin(&mut self, query_changed: bool) -> (u64, u64) {
        self.search_version += 1;
        if query_changed {
            self.query_version += 1;
        }
        (self.search_version, self.query_version)
    }

    fn accepts(&self, search_version: u64) -> bool {
        self.search_version == search_version
    }

    fn publish(&mut self, query_version: u64) {
        self.rows_query_version = query_version;
    }

    fn is_stale(&self) -> bool {
        self.rows_query_version != self.query_version
    }
}

/// How Enter on a block row went, decided off the draw thread.
enum Performed {
    /// The block asks first; the question goes to the menu.
    Asks(String),
    Failed(String),
    Done,
}
/// A search takes a few ms, runs one at a time, and one that is stale by its
/// turn never starts (see `query::run_newest`), so a longer wait only shows
/// up as typing lag. Two keys that land together still share one search.
const DEBOUNCE: Duration = Duration::from_millis(10);
/// A row's picture, or the glyph that stands in for it.
const EMPTY_STATE_H: f32 = 200.0;
const EMPTY_STATE_ICON: f32 = 36.0;
const EMPTY_STATE_PADDING_X: f32 = 24.0;
const EMPTY_STATE_PADDING_Y: f32 = 32.0;
const EMPTY_STATE_GAP: f32 = 6.0;
const EMPTY_HELP_MAX_W: f32 = 360.0;
const NO_RESULTS: &str = "No results";
const PASTE_NOTHING: &str = "Select a file or folder to paste";
static HINT_LEVEL: Hint = Hint::new(&[
    Piece::Id(shortcuts::ACTIONS, "Actions"),
    Piece::Id(shortcuts::BACK, "Back"),
]);
const FOOTER_CONTEXT_DEFAULT: &str = "Talaria";
const FOOTER_CONTEXT_HELP: &str = "Help";
const FOOTER_CONTEXT_SETTINGS: &str = "Settings";
const FOOTER_PADDING_X: f32 = theme::ROW_INSET + theme::ROW_PADDING_X;
const FOOTER_GAP: f32 = 12.0;
const FOOTER_BRAND_GAP: f32 = 6.0;
const FOOTER_MARK: f32 = 13.0;
const FOOTER_ACTION_GAP: f32 = 10.0;
const FOOTER_CAP_GAP: f32 = 5.0;
const FOOTER_DIVIDER_H: f32 = 12.0;
const FOOTER_KEY_PADDING_X: f32 = 5.0;
const FOOTER_KEY_PADDING_Y: f32 = 2.0;
const FOOTER_KEY_SIZE_STEP: f32 = 3.0;
const FOOTER_LABEL_SIZE_STEP: f32 = 2.0;
const FOOTER_MIN_FONT: f32 = 9.0;
const FOOTER_KEY_RADIUS_DIV: f32 = 1.5;
/// Right clearance on a screen with a floating bottom-right button (Save Config).
const FOOTER_FLOAT_CLEARANCE: f32 = 136.0;
const BREADCRUMB_SEPARATOR: &str = "  \u{203a}  ";
const TRASH_LABEL: &str = "Trash";
/// The quick-folder pin for the OS trash: `Trash` here, `Recycle Bin` on
/// Windows.
const TRASH_PIN_IDS: [&str; 2] = ["quickfolder:trash", "quickfolder:recycle bin"];
const APP_EXCLUDE_KEY: &str = "app_exclude_names";
const FRESH_CONFIG_ASK: &str = "Create a fresh config?";
const ROW_ICON: f32 = 20.0;
/// An emoji fills most of its tile, less its font's bearings.
const ROW_EMOJI_SCALE: f32 = 0.8;
const ROW_IMAGES: usize = 64;
/// The declared tile's inset around the icon, the ring included.
const DECLARED_PAD: f32 = 1.0;
const FRESH_CONFIG_DONE: &str = "Config reset to defaults";
const FRESH_CONFIG_FAILED: &str = "Reset failed";
/// `look_indexing::UsageAction::EXECUTE`: a block run ranks like an open.
const USAGE_EXECUTE: &str = "execute";

/// What the last hide left behind, see `Launcher::retained`. The screen
/// outlives the retention window, the query does not.
#[derive(Default)]
pub struct Retained {
    pub query: String,
    pub screen: Option<(usize, String)>,
    pub settings: Option<settings::Kept>,
    /// Kept until cleared or opened, as on macOS.
    pub picks: Vec<Row>,
}

impl Retained {
    /// Past the retention window only the screen, settings and picks stay.
    pub fn expire(self) -> Self {
        Self {
            screen: self.screen,
            picks: self.picks,
            settings: self.settings,
            ..Default::default()
        }
    }
}

pub struct Launcher {
    pub(crate) shell: Shell,
    input: Entity<SearchInput>,
    icons: Entity<IconStore>,
    row_images: Entity<PreviewImages>,
    pub(crate) banner: Banner,
    health: Vec<HealthIssue>,
    rows: Arc<Vec<Row>>,
    selected: usize,
    scroll: UniformListScrollHandle,
    mode: Mode,
    picked: Picked,
    confirm: Option<Confirm>,
    power_running: bool,
    menu: Option<Menu>,
    pub(crate) bar: Bar,
    /// The last autocomplete fetch: a search that re-runs for the same
    /// query (a keystroke undone, the index refreshing) takes it as is.
    pub(crate) commands: Commands,
    /// The command screen is up: it owns the window and the keys.
    command_mode: bool,
    pub(crate) settings: Settings,
    /// Ctrl+, : the settings screen is up, in the command screen's frame.
    settings_open: bool,
    /// A sources reload in flight, and whether another was asked for
    /// meanwhile: run one at a time, so an older pass cannot publish last.
    sources_reload: SourcesReload,
    /// Ctrl+H: the help screen, in the same frame.
    pub(crate) help: Help,
    /// Version and update status, shown by settings and help.
    pub(crate) update: Update,
    levels: Levels,
    /// A selection to put back once the rows it names are on screen, and
    /// the query it was captured under: a level was just left.
    pending_restore: Option<(String, String)>,
    /// The query the user last moved the cursor under.
    navigated: Option<String>,
    /// Bumped on every menu open and close, so a list still resolving when
    /// the user moved on cannot open behind them.
    menu_token: u64,
    /// Tracks which search and query/level produced `rows`; stale answers are
    /// dropped and prior-query rows are kept non-actionable while searching.
    freshness: QueryFreshness,
    /// A search for the current text is out; "No results" waits for it.
    searching: bool,
    /// The last search came back empty and "No results" is on screen. While
    /// the next one is out the panel and its hint stay, rather than blanking
    /// and coming back on every key typed into a query that matches nothing.
    no_results_shown: bool,
    /// The background picture being decoded, so a frame does not ask twice.
    backdrop_loading: Option<bgimage::Key>,
    /// A picture that would not decode is not tried again every frame.
    backdrop_failed: Option<bgimage::Key>,
    /// The selection pill's top, in rows, gliding between them.
    pill: Entity<TransitionState<f32>>,
    /// Set when the selection moves, read by the pill's paint: while the
    /// pill glides the viewport follows it, so the uniform list, which
    /// would jump, scrolls on the pill's own curve. The wheel owns the
    /// list the rest of the time.
    follow_pill: Rc<Cell<bool>>,
    /// Bumped each time `rows` is replaced; the pill lands on a new set
    /// without a glide.
    rows_epoch: u64,
    /// The `rows_epoch` the pill last landed on.
    pill_rows: u64,
    /// Keys the results entrance each time search starts.
    results_epoch: u64,
    last_selected: usize,
    was_home: bool,
    /// Bumped per confirm bar shown, keying its entrance.
    confirm_seq: u64,
    /// Which confirm button has the keyboard: yes, else no. Enter answers it.
    confirm_yes: bool,
    /// The last key pressed in this window. Ignore repeats without that press.
    pressed: Option<String>,
    _search: Option<Task<()>>,
}

impl Launcher {
    pub fn new(shell: Shell, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = input_for(cx);
        cx.subscribe(&input, |this, _, _: &Changed, cx| this.search(cx))
            .detach();
        let scale = window.scale_factor();
        let icons = cx.new(|_| IconStore::new(scale));
        cx.observe(&icons, |_, _, cx| cx.notify()).detach();
        let row_images = cx.new(|cx| PreviewImages::with_capacity(ROW_IMAGES, cx));
        let command_input = input_for(cx);
        cx.subscribe(&command_input, |this, _, _: &Changed, cx| {
            this.commands.input_changed(cx)
        })
        .detach();
        let focus_handle = input.read(cx).focus_handle.clone();
        window.focus(&focus_handle, cx);
        // Windows: hide when another app takes the foreground (a click
        // elsewhere, Alt+Tab, a virtual desktop or tiling WM workspace
        // switch), as macOS does when the app resigns active. Without it the
        // popup stays on screen unfocused, and the next hotkey press hides it
        // instead of giving it the keyboard back. gpui's activation observer
        // misses the deactivation of the reused window, so this polls the
        // foreground owner while the launcher is up; the task ends with the
        // launcher, which every hide replaces.
        {
            let on_blur = shell.clone();
            cx.spawn(async move |this, cx| {
                // The show records whether its raise took the foreground,
                // so a switch away before this task first runs still counts
                // as leaving. Check before the first wait for the same reason.
                let mut seen_foreground = crate::host::take_raised();
                loop {
                    if this.upgrade().is_none() {
                        break;
                    }
                    if crate::host::foreground_is_ours() {
                        seen_foreground = true;
                    } else if seen_foreground {
                        on_blur.hide();
                        break;
                    }
                    cx.background_executor().timer(BLUR_POLL).await;
                }
            })
            .detach();
        }
        // The System theme follows a light/dark or accent change made while
        // Talaria was hidden.
        let system_moved = theme::system_look_moved()
            && theme::entries().get("ui_theme").map(String::as_str) == Some(theme::SYSTEM_THEME);
        if system_moved {
            theme::install(Theme::from_config());
        }

        let mut this = Self {
            shell,
            input,
            icons,
            row_images,
            banner: Banner::default(),
            health: Vec::new(),
            rows: Arc::new(Vec::new()),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            mode: Mode::Search,
            picked: Picked::default(),
            confirm: None,
            power_running: false,
            menu: None,
            bar: Bar::default(),
            commands: Commands::new(command_input, cx),
            command_mode: false,
            settings: Settings::new(cx),
            settings_open: false,
            sources_reload: SourcesReload::default(),
            help: Help::new(cx),
            update: Update::new(),
            levels: Levels::default(),
            pending_restore: None,
            navigated: None,
            menu_token: 0,
            backdrop_loading: None,
            backdrop_failed: None,
            pill: cx.new(|_| motion::rest(0.0)),
            follow_pill: Rc::new(Cell::new(false)),
            rows_epoch: 1,
            pill_rows: 0,
            results_epoch: 0,
            last_selected: 0,
            was_home: true,
            confirm_seq: 0,
            confirm_yes: false,
            pressed: None,
            freshness: QueryFreshness::default(),
            searching: false,
            no_results_shown: false,
            _search: None,
        };
        // Issues reported before this window existed.
        this.set_health(linows_backend::health::get_health_issues(), cx);
        this.bar.refresh(cx);
        bg::fetch(cx, blocks::refresh, |_, (), _| {});
        this
    }

    pub fn query(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_string()
    }

    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text(text, cx));
    }

    pub(crate) fn leave_command(&mut self, cx: &mut Context<Self>) -> bool {
        !self.command_mode || self.commands.exit(cx)
    }

    /// What a hide leaves behind for the retention rule: the command screen
    /// that was up, with the text in its box, else the query.
    pub fn retained(&self, cx: &gpui::App) -> Retained {
        if self.command_mode {
            Retained {
                screen: Some((
                    self.commands.active_index(),
                    self.commands.input().read(cx).text().to_string(),
                )),
                picks: self.picked.items().to_vec(),
                ..Default::default()
            }
        } else {
            Retained {
                query: self.query(cx),
                screen: None,
                settings: self.settings_open.then(|| self.settings.kept()),
                picks: self.picked.items().to_vec(),
            }
        }
    }

    /// A short dismissal undone: the screen comes back as left, or the query
    /// selected whole so the next keystroke replaces it and Right edits it.
    pub fn restore(&mut self, retained: Retained, cx: &mut Context<Self>) {
        self.picked.restore(retained.picks);
        if let Some((index, text)) = &retained.screen {
            self.enter_command_mode(*index, text, cx);
        } else if let Some(kept) = retained.settings {
            self.settings_open = true;
            self.settings.resume(kept, cx);
        } else if !retained.query.is_empty() {
            self.input.update(cx, |input, cx| {
                input.set_text(&retained.query, cx);
                input.select_all(cx);
            });
        }
    }

    /// The control socket's keystroke, through the same handler a real one
    /// reaches.
    pub fn press_key(&mut self, keystroke: gpui::Keystroke, cx: &mut Context<Self>) {
        self.handle_key(&keystroke, cx);
    }

    /// Run the query again: a keystroke, or the index finishing a refresh.
    /// The rows come back off the UI thread; a stale answer is dropped.
    /// A pin the index just gained shows up too.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.bar.refresh_pins(cx);
        self.run_search(false, cx);
    }

    /// The backend's setup problems: the sticky notice shows the ones not
    /// yet dismissed.
    pub fn set_health(&mut self, issues: Vec<HealthIssue>, cx: &mut Context<Self>) {
        self.banner
            .set_sticky(health::notice(&issues).map(|text| Message {
                text,
                tone: Tone::Warning,
                copy: None,
            }));
        self.health = issues;
        cx.notify();
    }

    pub(crate) fn dismiss_health(&mut self, cx: &mut Context<Self>) {
        health::dismiss(&self.health);
        self.banner.set_sticky(None);
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.run_search(true, cx);
    }

    fn run_search(&mut self, query_changed: bool, cx: &mut Context<Self>) {
        let (version, query_version) = self.freshness.begin(query_changed);
        self.searching = false;
        self._search = None;
        let query = self.input.read(cx).text().to_string();
        // A level owns the list: its rows are produced live and are not in
        // the index, so typing filters them rather than searching.
        if self.levels.is_active() {
            self.mode = Mode::Search;
            self.no_results_shown = false;
            self.close_menu();
            self.set_rows(self.levels.rows(&query));
            self.freshness.publish(query_version);
            self.selected = 0;
            cx.notify();
            return;
        }
        // `:cmd <args>` jumps into that command's panel with the args.
        if let Some((index, prefill)) = commands::inline_command(&query) {
            let prefill = prefill.to_string();
            self.enter_command_mode(index, &prefill, cx);
            return;
        }
        let home = query.trim().is_empty();
        let (mode, _) = Mode::of(&query);
        if home || mode != self.mode {
            self.no_results_shown = false;
        }
        self.mode = mode;
        self.close_menu();
        if home {
            self.set_rows(Vec::new());
            self.freshness.publish(query_version);
            self.selected = 0;
            cx.notify();
            return;
        }
        // Catalog rows are local. Refresh them before Enter can open a stale row.
        if mode.is_menu() {
            self.finish_search(query::run(&query), &query, query_version, cx);
            return;
        }
        // From an empty list there is nothing to spare by waiting.
        let debounce = !self.rows.is_empty();
        self.searching = true;
        // Taken now, so a key typed during the debounce already makes it stale.
        let ticket = query::ticket();
        self._search = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(DEBOUNCE).await;
            }
            let typed = query.clone();
            let rows = bg::blocking(move || {
                let query = typed;
                let started = std::time::Instant::now();
                let rows = query::run_newest(ticket, &query)?;
                if crate::probe_wanted() {
                    eprintln!(
                        "search {:.1} ms rows={} query={query:?}",
                        started.elapsed().as_secs_f64() * 1000.0,
                        rows.len()
                    );
                }
                Some(rows)
            })
            .get()
            .await;
            // Stale before its turn: the newer search fills the list.
            let Some(rows) = rows else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !this.freshness.accepts(version) {
                    return;
                }
                this.finish_search(rows, &query, query_version, cx);
            });
        }));
    }

    fn finish_search(
        &mut self,
        rows: Vec<Row>,
        query: &str,
        query_version: u64,
        cx: &mut Context<Self>,
    ) {
        self.searching = false;
        self.freshness.publish(query_version);
        // Empty again: nothing on screen changes, so nothing is redrawn.
        if rows.is_empty() && self.rows.is_empty() && self.no_results_shown {
            return;
        }
        self.no_results_shown = rows.is_empty();
        self.publish(rows, query);
        if let Some((for_query, id)) = self.pending_restore.take()
            && for_query == query
            && let Some(at) = self.rows.iter().position(|r| r.id == id)
        {
            self.selected = at;
        }
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Top);
        cx.notify();
    }

    /// New rows for `query`: the selection stays on the row the user moved
    /// to under it, or lands on the first row.
    fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = Arc::new(rows);
        self.rows_epoch += 1;
    }

    fn publish(&mut self, rows: Vec<Row>, query: &str) {
        let kept = (self.navigated.as_deref() == Some(query))
            .then(|| self.rows.get(self.selected))
            .flatten()
            .and_then(|old| rows.iter().position(|r| r.id == old.id));
        self.selected = kept.unwrap_or(0).min(rows.len().saturating_sub(1));
        self.set_rows(rows);
    }

    // --- Levels ----------------------------------------------------------------

    /// Open `block_id` as a level below `parent`, which is passed in rather
    /// than read from the selection: the user may have moved on.
    fn descend(&mut self, block_id: String, title: String, parent: Row, cx: &mut Context<Self>) {
        let token = self.levels.begin();
        let restored_query = self.input.read(cx).text().to_string();
        let restored_selection = Some(parent.id.clone());
        let args = sources::RowArgs {
            candidate_id: parent.id.clone(),
            row_title: parent.title.clone(),
            row_path: parent.path.clone(),
            query: restored_query.clone(),
            ancestors: self.levels.ancestors(),
        };
        bg::fetch(
            cx,
            move || sources::source_rows(block_id, args),
            move |this, level, cx| {
                if !this.levels.holds(token) {
                    return;
                }
                if let Some(error) = level.error {
                    // An empty level and a broken command look identical
                    // once inside one, so neither is entered.
                    this.banner.show(
                        format!("{title}: {error}"),
                        Tone::Error,
                        actions::BANNER_SECONDS,
                        cx,
                    );
                    return;
                }
                if level.truncated {
                    this.banner.show(
                        format!("{title}: showing the first {}", level.rows.len()),
                        Tone::Info,
                        actions::BANNER_SECONDS,
                        cx,
                    );
                }
                let frame =
                    levels::frame(level, title, &parent, restored_query, restored_selection);
                this.levels.push(frame);
                this.enter_level(cx);
            },
        );
    }

    /// A level was pushed: the query that got here means nothing now, and
    /// the launcher's other modes have nothing to say inside one.
    fn enter_level(&mut self, cx: &mut Context<Self>) {
        self.close_menu();
        self.set_query("", cx);
    }

    /// Escape: back one level, with the query and selection it opened from,
    /// so descending and coming back is free rather than a re-search.
    fn pop_level(&mut self, cx: &mut Context<Self>) {
        let Some(left) = self.levels.pop() else {
            return;
        };
        if let Some(id) = left.restored_selection {
            self.pending_restore = Some((left.restored_query.clone(), id));
        }
        self.set_query(&left.restored_query, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.handle_key(&event.keystroke, cx);
    }

    fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open && self.settings.is_recording() {
            self.settings.record_modifiers(event.modifiers, cx);
        }
    }

    /// Ahead of the field's text input, so a stale repeat types nothing either.
    fn drop_stale_repeat(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke.key;
        if !event.is_held {
            self.pressed = Some(key.clone());
        } else if self.pressed.as_ref() != Some(key) {
            cx.stop_propagation();
        }
    }

    fn handle_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) {
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        // A listening recorder takes every key, the app-wide chords too.
        if self.settings_open && self.settings.is_recording() {
            self.settings.handle_key(ks, cx);
            cx.stop_propagation();
            return;
        }
        let bindings = bindings::get();
        // Answered on every screen; help excepted, since settings owns its keys.
        let app_wide = match bindings.hit(ks, Scope::AppWide) {
            Some(shortcuts::SETTINGS) => {
                self.toggle_settings(cx);
                true
            }
            Some(shortcuts::RELOAD_CONFIG) => {
                self.reload_config(cx);
                true
            }
            Some(shortcuts::HELP) if !self.settings_open => {
                self.toggle_help(cx);
                true
            }
            _ => false,
        };
        if app_wide {
            cx.stop_propagation();
            return;
        }
        if ks.modifiers.alt && shift && ks.key == "q" {
            self.quit();
            cx.stop_propagation();
            return;
        }
        if self.help.open {
            if self.help.handle_key(ks, cx) == KeyOutcome::Exit {
                self.toggle_help(cx);
            }
            cx.stop_propagation();
            return;
        }
        // The confirm bar owns every key while it asks, over any screen.
        if self.confirm.is_some() {
            match ks.key.as_str() {
                "y" => self.settle_confirm(true, cx),
                "n" | "escape" => self.settle_confirm(false, cx),
                "enter" => self.settle_confirm(self.confirm_yes, cx),
                "left" | "right" | "up" | "down" | "tab" => {
                    self.confirm_yes = !self.confirm_yes;
                    cx.notify();
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        // The settings screen owns every key, as the webview's does.
        if self.settings_open {
            match self.settings.handle_key(ks, cx) {
                KeyOutcome::Consumed => cx.stop_propagation(),
                KeyOutcome::Exit => {
                    self.close_settings(cx);
                    cx.stop_propagation();
                }
                KeyOutcome::Pass => {
                    if self.field_key(ks, cx) {
                        cx.stop_propagation();
                    }
                }
            }
            return;
        }
        // The bar's slot, on the modifiers its digits are bound with.
        if !self.command_mode
            && bindings.holds_modifiers(shortcuts::APPS_FOCUS, ks)
            && let Some(digit) = digit_key(&ks.key)
            && self.bar.activate_key(digit, &self.shell)
        {
            cx.stop_propagation();
            return;
        }
        // The command screen owns its keys; what it passes on is editing
        // in its own box.
        if self.command_mode {
            match self.commands.handle_key(ks, cx) {
                KeyOutcome::Consumed => cx.stop_propagation(),
                KeyOutcome::Exit => {
                    self.exit_command_mode(cx);
                    cx.stop_propagation();
                }
                KeyOutcome::Pass => {
                    if self.commands.has_search_input() && self.field_key(ks, cx) {
                        cx.stop_propagation();
                    }
                }
            }
            return;
        }
        // The action menu owns its keys: movement, Enter and Escape.
        if self.menu.is_some() {
            let vim = ctrl && !shift && (ks.key == "j" || ks.key == "k");
            let consumed = match ks.key.as_str() {
                "down" => self.move_menu(1, cx),
                "up" => self.move_menu(-1, cx),
                "j" if vim => self.move_menu(1, cx),
                "k" if vim => self.move_menu(-1, cx),
                "n" if ctrl && !shift => self.move_menu(1, cx),
                "enter" => {
                    let at = self.menu.as_ref().map_or(0, |m| m.focused);
                    self.activate_menu_item(at, cx);
                    true
                }
                "escape" => {
                    self.close_menu();
                    cx.notify();
                    true
                }
                _ => false,
            };
            if consumed {
                cx.stop_propagation();
                return;
            }
        }
        // Chords first, so one on Enter or an arrow wins over the fixed key.
        let menu = self.mode.is_menu();
        let handled = match bindings.hit(ks, Scope::Launcher) {
            Some(shortcuts::WEB_SEARCH) => self.search_web(cx),
            Some(shortcuts::OPEN_PICKED) if !self.picked.is_empty() => {
                self.open_all_picked(cx);
                true
            }
            Some(shortcuts::COMMAND_MODE) => {
                self.enter_command_mode(self.commands.last_regular(), "", cx);
                true
            }
            Some(shortcuts::CLIPBOARD) => {
                if let Some(index) = Commands::index_of("clip") {
                    self.enter_command_mode(index, "", cx);
                }
                true
            }
            Some(shortcuts::ACTIONS) if !menu => {
                self.open_menu(cx);
                true
            }
            Some(shortcuts::EDIT) if !menu => self.run_tool(actions::EDIT, cx),
            Some(shortcuts::TERMINAL) if !menu => self.run_tool(actions::TERMINAL, cx),
            Some(shortcuts::CLEAR_PICKS) => {
                self.clear_picked(cx);
                true
            }
            Some(shortcuts::PICK) if !menu => self.toggle_pick(cx),
            Some(shortcuts::HIDE_APP) => self.hide_selected_app(cx),
            Some(shortcuts::COPY) => self.copy(cx),
            Some(shortcuts::REVEAL) if !menu => self.reveal_selected(cx),
            Some(shortcuts::RUN_AS_ADMIN) if !menu => self.run_as_admin(cx),
            Some(shortcuts::NEW_INSTANCE)
                if !menu
                    && self.menu.is_none()
                    && self
                        .selected_row()
                        .is_some_and(actions::launches_new_instance) =>
            {
                self.launch_new_instance(cx)
            }
            Some(shortcuts::TRASH) if !menu => self.delete(cx),
            Some(shortcuts::PASTE) if !menu => self.paste_selected(cx),
            _ => match ks.key.as_str() {
                "escape" => self.escape(cx),
                "enter" => self.open_selected(cx),
                "down" => self.move_selection(1, cx),
                "up" => self.move_selection(-1, cx),
                "tab" => self.move_selection(if shift { -1 } else { 1 }, cx),
                "n" if ctrl => self.move_selection(1, cx),
                _ => false,
            },
        };
        if handled || self.field_key(ks, cx) {
            cx.stop_propagation();
        }
    }

    /// The keys that edit whichever field is up: the search bar, or the
    /// command panel's box.
    fn field_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        match ks.key.as_str() {
            "backspace" if ctrl => self.edit(cx, SearchInput::delete_word_back),
            "w" if ctrl => self.edit(cx, SearchInput::delete_word_back),
            "backspace" => self.edit(cx, SearchInput::backspace),
            "delete" => self.edit(cx, SearchInput::delete),
            "left" if ctrl => self.edit(cx, move |i, cx| i.word_left(shift, cx)),
            "right" if ctrl => self.edit(cx, move |i, cx| i.word_right(shift, cx)),
            "left" => self.edit(cx, move |i, cx| i.left(shift, cx)),
            "right" => self.edit(cx, move |i, cx| i.right(shift, cx)),
            "home" => self.edit(cx, move |i, cx| i.home(shift, cx)),
            "end" => self.edit(cx, move |i, cx| i.end(shift, cx)),
            "a" if ctrl => self.edit(cx, SearchInput::select_all),
            "u" if ctrl => self.edit(cx, SearchInput::clear),
            "v" if ctrl => self.paste(cx),
            "c" if ctrl && self.command_mode => self.copy(cx),
            _ => false,
        }
    }

    /// The field the keys edit right now.
    fn field(&self) -> Entity<SearchInput> {
        if self.settings_open {
            self.settings
                .editing_field()
                .unwrap_or_else(|| self.input.clone())
        } else if self.command_mode {
            self.commands.input().clone()
        } else {
            self.input.clone()
        }
    }

    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        op: impl FnOnce(&mut SearchInput, &mut Context<SearchInput>),
    ) -> bool {
        self.field().update(cx, op);
        true
    }

    /// Where the keys land: the settings screen's own handle while no box
    /// there edits, else the field.
    fn focus_target(&self, cx: &gpui::App) -> gpui::FocusHandle {
        if self.settings_open && self.settings.editing_field().is_none() {
            self.settings.focus_handle()
        } else if self.help.open {
            self.help.focus_handle()
        } else if self.command_mode && !self.settings_open {
            self.commands.focus(cx)
        } else {
            self.field().read(cx).focus_handle.clone()
        }
    }

    // --- Help ----------------------------------------------------------------------

    /// Leave the process, the way the socket's `quit` does.
    pub(crate) fn quit(&self) {
        self.shell.send(crate::Command::Quit);
    }

    fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.close_menu();
        self.confirm = None;
        self.help.toggle();
        cx.notify();
    }

    /// The help screen in the command screen's frame.
    fn help_screen(&mut self, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.help.render(th, &self.update, cx).into_any_element();
        let hint = self.help.hint();
        self.screen(body, FOOTER_CONTEXT_HELP, Some(hint), None, th, cx)
    }

    // --- Settings ----------------------------------------------------------------

    fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(cx);
        } else {
            self.open_settings(cx);
        }
    }

    /// Opens over whatever was up; a command screen is left first, as the
    /// webview does.
    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.command_mode {
            self.exit_command_mode(cx);
            if self.command_mode {
                return;
            }
        }
        self.close_menu();
        self.confirm = None;
        self.settings_open = true;
        self.settings.enter(cx);
        cx.notify();
    }

    /// Esc discards what was not saved: the config as last loaded is the
    /// theme again.
    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.leave();
        self.settings_open = false;
        theme::install(Theme::from_config());
        self.set_query("", cx);
        cx.notify();
    }

    /// Ctrl+Shift+; : the file was edited by hand. The theme, the fonts and
    /// the engine read it again; the settings screen, if up, too.
    pub(crate) fn reload_config(&mut self, cx: &mut Context<Self>) {
        theme::load();
        bindings::load();
        fonts::ensure_family(cx, &theme::get().font_family);
        if self.settings_open {
            self.settings.reload(cx);
        }
        self.bar.reload(cx);
        bg::fetch(cx, blocks::reload_engine, |this, (), cx| {
            crate::hotkey::set_active(true);
            this.banner.show(
                settings::RELOADED.to_string(),
                Tone::Info,
                settings::RELOADED_SECS,
                cx,
            );
        });
        cx.notify();
    }

    /// A source file changed from the Extend tab: the engine reads the
    /// sources again and restarts connectors, the block catalog follows,
    /// and the tab re-reads once that is done. The config and the settings'
    /// working copy are left alone.
    pub(crate) fn reload_sources(&mut self, cx: &mut Context<Self>) {
        if self.sources_reload.running {
            self.sources_reload.again = true;
            return;
        }
        self.sources_reload.running = true;
        bg::fetch(cx, blocks::reload_engine, |this, (), cx| {
            this.sources_reload.running = false;
            if std::mem::take(&mut this.sources_reload.again) {
                this.reload_sources(cx);
            } else if this.settings_open {
                this.settings.read_extend(cx);
            }
        });
    }

    /// Create Fresh Config: the question, then the defaults written over
    /// the file and everything that reads it read again.
    pub(crate) fn fresh_config(&mut self, cx: &mut Context<Self>) {
        let on_yes: OnYes = Box::new(|_, cx| {
            bg::fetch(
                cx,
                || {
                    config::reset_config()?;
                    blocks::reload_engine();
                    app_state().force_index_refresh();
                    Ok::<(), String>(())
                },
                |this, result, cx| match result {
                    Ok(()) => {
                        theme::load();
                        bindings::load();
                        fonts::ensure_family(cx, &theme::get().font_family);
                        crate::hotkey::set_active(true);
                        this.settings.reload(cx);
                        this.bar.reload(cx);
                        this.banner.show(
                            FRESH_CONFIG_DONE.into(),
                            Tone::Success,
                            banner::SHORT,
                            cx,
                        );
                    }
                    Err(err) => this.banner.show(
                        format!("{FRESH_CONFIG_FAILED}: {err}"),
                        Tone::Error,
                        banner::SHORT,
                        cx,
                    ),
                },
            );
        });
        self.ask(
            Confirm {
                title: FRESH_CONFIG_ASK.into(),
                detail: format!(
                    "{} is replaced by the defaults",
                    config::config_file_path().display()
                ),
                glyph: Some(glyphs::REFRESH),
                on_yes: Some(on_yes),
            },
            cx,
        );
    }

    // --- Command screen --------------------------------------------------------

    pub(crate) fn toggle_pin(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        bg::fetch(
            cx,
            move || barslot::toggle_pin(&id),
            move |this, change, cx| {
                let (text, tone) = match change {
                    Ok(PinChange::Pinned) => (format!("{title} pinned to the bar"), Tone::Success),
                    Ok(PinChange::Unpinned) => (format!("{title} unpinned"), Tone::Info),
                    Ok(PinChange::Full) => (
                        format!(
                            "The bar holds {} apps; unpin one first",
                            bar_slot::MAX_PINNED
                        ),
                        Tone::Info,
                    ),
                    Err(err) => (format!("Pin failed: {err}"), Tone::Error),
                };
                theme::load();
                this.bar.refresh_pins(cx);
                this.banner.show(text, tone, banner::MEDIUM, cx);
            },
        );
    }

    fn enter_command_mode(&mut self, index: usize, prefill: &str, cx: &mut Context<Self>) {
        self.close_menu();
        self.confirm = None;
        self.command_mode = true;
        self.commands.enter(index, prefill, cx);
        // The screen has its own field; the query that opened it is spent, so
        // the next summon lands on home, as both references do.
        self.set_query("", cx);
        cx.notify();
    }

    /// Back to the empty home screen.
    fn exit_command_mode(&mut self, cx: &mut Context<Self>) {
        if !self.commands.exit(cx) {
            return;
        }
        self.command_mode = false;
        self.set_query("", cx);
        cx.notify();
    }

    /// Escape leaves a level, then a mode, before it hides the launcher.
    fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.levels.is_active() {
            self.pop_level(cx);
        } else if self.mode.is_prefixed() {
            self.set_query("", cx);
        } else {
            self.shell.hide();
        }
        true
    }

    fn rows_stale(&self) -> bool {
        self.freshness.is_stale()
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        self.close_menu();
        if !self.rows_stale() && !self.rows.is_empty() {
            let len = self.rows.len() as isize;
            self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
            self.navigated = Some(self.input.read(cx).text().to_string());
            cx.notify();
        }
        true
    }

    /// The selected row when `self.rows` belongs to the current query or level.
    /// Returns `None` while prior-query rows are still shown, so Enter and row
    /// shortcuts never act on stale results.
    fn selected_row(&self) -> Option<&Row> {
        (!self.rows_stale())
            .then(|| self.displayed_selected_row())
            .flatten()
    }

    /// The row currently highlighted on screen, including while a newer query
    /// is still debouncing or running.
    fn displayed_selected_row(&self) -> Option<&Row> {
        self.picked().map(|i| &self.rows[i])
    }

    fn picked(&self) -> Option<usize> {
        (self.selected < self.rows.len()).then_some(self.selected)
    }

    /// Ctrl+Shift+Enter (Windows): launch the selected app or script elevated.
    fn run_as_admin(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        let Open::Path { usage } = row.open else {
            return self.open_selected(cx);
        };
        if !actions::is_elevatable(&row) {
            self.banner
                .show(NOT_ELEVATABLE.into(), Tone::Info, banner::SHORT, cx);
            return true;
        }
        let shell = self.shell.clone();
        let path = row.path.clone();
        let id = row.id.clone();
        let query = self.query(cx);
        bg::fetch(
            cx,
            move || launch::open_elevated(&shell, &path),
            move |this, outcome, cx| match outcome {
                Ok(()) => {
                    engine::record_usage_for_query(app_state(), &id, usage, &query);
                }
                Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
            },
        );
        true
    }

    /// Ctrl+N: launch the selected app again, even when it already runs.
    fn launch_new_instance(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        let Open::Path { usage } = row.open else {
            return true;
        };
        match launch::open_new_instance(&self.shell, row.path, Some(&row.kind), Some(&row.id)) {
            Ok(()) => {
                engine::record_usage(app_state(), &row.id, usage);
            }
            Err(err) => self.banner.show(err, Tone::Error, banner::MEDIUM, cx),
        }
        true
    }

    /// Enter: what the row says. The backend opens paths and hides the
    /// launcher through the shell; a URL goes to the browser and the history;
    /// a calculator result goes to the clipboard.
    fn open_selected(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm.is_some() {
            return true;
        }
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        match row.open {
            Open::Path { .. } if row.declared() => self.perform_source_row(row, false, cx),
            Open::Path { usage } => {
                let query = self.query(cx);
                match launch::open_path(&self.shell, row.path, Some(&row.kind), Some(&row.id)) {
                    Ok(()) => {
                        engine::record_usage_for_query(app_state(), &row.id, usage, &query);
                    }
                    Err(err) => eprintln!("open {}: {err}", row.title),
                }
            }
            Open::Url(url) => {
                self.open_url(&url);
                cx.background_executor()
                    .spawn(async move {
                        weburl::record_url_hit(&url);
                    })
                    .detach();
            }
            Open::Calc { raw, .. } => {
                let shell = self.shell.clone();
                bg::fetch(
                    cx,
                    move || clipboard_write::copy_to_clipboard(&raw),
                    move |this, outcome, cx| match outcome {
                        Ok(()) => shell.hide(),
                        Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
                    },
                );
            }
            Open::Prefix(prefix) => self.set_query(&prefix, cx),
            Open::Command(id) if self.mode == Mode::CommandMenu || self.mode == Mode::Search => {
                if let Some(index) = Commands::index_of(&id) {
                    let entry = &crate::modes::COMMAND_ENTRIES[index];
                    if let Some(power) = &entry.power {
                        if !self.power_running {
                            self.pressed = None;
                            power.activate(entry.glyph, self, cx);
                        }
                    } else {
                        self.enter_command_mode(index, "", cx);
                    }
                }
            }
            Open::Command(_) => {}
            Open::Settings if self.mode == Mode::Search => {
                self.open_settings(cx);
            }
            Open::Settings => {}
        }
        true
    }

    pub(crate) fn open_url(&self, url: &str) {
        if let Err(err) = launch::open_path(&self.shell, url.to_string(), Some("browser"), None) {
            eprintln!("open {url}: {err}");
        }
    }

    /// Ctrl+Enter: the query as a web search.
    fn search_web(&mut self, cx: &mut Context<Self>) -> bool {
        let query = self.input.read(cx).text().to_string();
        if let Some(url) = self.web_search_url(&query) {
            self.open_url(&url);
        }
        true
    }

    /// Read the engine per search, so a Settings save applies without a restart.
    fn web_search_url(&self, query: &str) -> Option<String> {
        let entries = theme::entries();
        let value = entries
            .get(weburl::WEB_SEARCH_ENGINE_KEY)
            .map(String::as_str)
            .unwrap_or_default();
        weburl::search_url(value, query)
    }

    /// Ctrl+F: through the declared file manager where the action applies,
    /// else the platform's own reveal. A block row with no path reveals the
    /// file that declared it.
    fn reveal_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        if !matches!(row.open, Open::Path { .. }) {
            return true;
        }
        if row.path.is_empty() && row.declared() {
            let args = actions::row_args(&row, &self.levels.ancestors(), &self.query(cx));
            let shell = self.shell.clone();
            bg::fetch(
                cx,
                move || {
                    let file = sources::source_block(args)?.file?;
                    Some(launch::reveal_path(&file))
                },
                move |_, outcome, _| {
                    if let Some(Ok(())) = outcome {
                        shell.hide();
                    }
                },
            );
            return true;
        }
        if actions::applies(actions::REVEAL, &row.kind) {
            return self.run_tool(actions::REVEAL, cx);
        }
        match launch::reveal_path(&row.path) {
            Ok(()) => self.shell.hide(),
            Err(err) => eprintln!("reveal: {err}"),
        }
        true
    }

    /// Ctrl+C: the field's selection when there is one, else the process's
    /// PID or the row's path.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(text) = self.field().read(cx).selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return true;
        }
        if self.command_mode {
            return false;
        }
        self.copy_selected_row(cx);
        true
    }

    /// The selected process's PID or row's path, whatever the field has
    /// selected: what "Copy path" names.
    fn copy_selected_row(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.is_hint() {
            return;
        }
        if !row.path.is_empty() {
            self.copy_text(row.path.clone(), "Copied to clipboard".to_string(), cx);
        }
    }

    /// `text` to the clipboard off the UI thread, then `done` or the failure
    /// as a toast.
    pub(crate) fn copy_text(&mut self, text: String, done: String, cx: &mut Context<Self>) {
        bg::fetch(
            cx,
            clipwrite::ordered(Box::new(move || clipboard_write::copy_to_clipboard(&text))),
            move |this, outcome, cx| match outcome {
                Ok(()) => this.banner.show(done, Tone::Success, banner::SHORT, cx),
                Err(_) => this
                    .banner
                    .show(COPY_FAILED.into(), Tone::Error, banner::MEDIUM, cx),
            },
        );
    }

    fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            // One line: the field is single-line, and a pasted path or query
            // never wants its newlines.
            let text = text.replace(['\r', '\n'], " ");
            self.field().update(cx, |input, cx| input.insert(&text, cx));
        }
        true
    }

    /// Ctrl+D: trash the selected files or folders.
    fn delete(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        match row.open {
            Open::Path { .. } if TRASH_PIN_IDS.contains(&row.id.as_str()) => {
                self.empty_trash(cx);
            }
            Open::Path { .. } if row.kind == "file" || row.kind == "folder" => {
                // The picks when there are any, as the webview trashes them.
                let paths = if self.picked.is_empty() {
                    vec![row.path]
                } else {
                    self.picked.paths()
                };
                self.clear_picked(cx);
                self.trash(paths, cx);
            }
            _ => self.banner.show(
                "Select a file or folder to delete".into(),
                Tone::Info,
                banner::MEDIUM,
                cx,
            ),
        }
        true
    }

    fn trash(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        bg::fetch(
            cx,
            move || trash::trash_paths(paths),
            |this, outcome, cx| {
                let (text, tone, seconds) = if outcome.failed.is_empty() {
                    (
                        format!("Moved {} to {TRASH_LABEL}", outcome.trashed),
                        Tone::Success,
                        banner::MEDIUM,
                    )
                } else if outcome.trashed == 0 {
                    let first = &outcome.failed[0];
                    let name = first.path.rsplit(['/', '\\']).next().unwrap_or(&first.path);
                    (
                        format!("Failed to trash {name}: {}", first.reason),
                        Tone::Error,
                        banner::READ,
                    )
                } else {
                    (
                        format!("Moved {}, {} failed", outcome.trashed, outcome.failed.len()),
                        Tone::Error,
                        banner::READ,
                    )
                };
                this.banner.show(text, tone, seconds, cx);
                app_state().request_index_refresh();
            },
        );
    }

    /// Ctrl+I: the same copy, then out of the way and into the app
    /// underneath. The blocker is asked first, since a banner behind a hidden
    /// window explains nothing; the copy happens either way.
    fn paste_selected(&mut self, cx: &mut Context<Self>) -> bool {
        if self.picked.is_empty() && self.rows_stale() {
            return true;
        }
        let Some(work) = self.paste_write().map(clipwrite::ordered) else {
            self.banner
                .show(PASTE_NOTHING.into(), Tone::Info, banner::PASTE_BLOCKED, cx);
            return true;
        };
        let shell: Arc<dyn LauncherWindow> = Arc::new(self.shell.clone());
        bg::fetch(
            cx,
            move || {
                work()?;
                Ok(paste::clipboard_paste_blocker())
            },
            move |this, outcome: Result<Option<String>, String>, cx| match outcome {
                Err(err) => this.banner.show(err, Tone::Error, banner::MEDIUM, cx),
                Ok(Some(blocker)) => {
                    this.banner
                        .show(blocker, Tone::Warning, banner::PASTE_BLOCKED, cx)
                }
                Ok(None) => paste::paste_into_focused_app(shell),
            },
        );
        true
    }

    /// Clips from `:clip`, the first already on the clipboard. The screen
    /// closes first, so the next open starts at home.
    pub(crate) fn paste_clips(
        &mut self,
        steps: Vec<clipboard_history::Step>,
        cx: &mut Context<Self>,
    ) {
        self.exit_command_mode(cx);
        clipboard_history::paste(Arc::new(self.shell.clone()), steps);
    }

    /// Ctrl+I pastes every picked item, or the selected file or folder.
    fn paste_write(&self) -> Option<clipwrite::Write> {
        if !self.picked.is_empty() {
            return Some(files_write(self.picked.paths()));
        }
        self.selected_row()
            .filter(|row| row.on_disk())
            .map(|row| files_write(vec![row.path.clone()]))
    }

    // --- Picked ----------------------------------------------------------------

    /// Ctrl+P: in or out of the picks. Files and folders only.
    fn toggle_pick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        if !picked::pickable(&row) {
            self.banner.show(
                "Only files or folders can be picked".into(),
                Tone::Info,
                banner::MEDIUM,
                cx,
            );
            return true;
        }
        self.picked.toggle(&row);
        self.picks_changed(cx);
        true
    }

    pub(crate) fn remove_picked(&mut self, at: usize, cx: &mut Context<Self>) {
        self.picked.remove(at);
        self.picks_changed(cx);
    }

    pub(crate) fn clear_picked(&mut self, cx: &mut Context<Self>) {
        if self.picked.is_empty() {
            return;
        }
        self.picked.clear();
        self.picks_changed(cx);
    }

    /// The picks go to the clipboard as files, so a paste in a file manager
    /// lands them, and the banner counts them.
    fn picks_changed(&mut self, cx: &mut Context<Self>) {
        let count = self.picked.len();
        if count == 0 {
            cx.notify();
            return;
        }
        bg::fetch(
            cx,
            clipwrite::ordered(files_write(self.picked.paths())),
            move |this, outcome, cx| {
                let (text, tone, seconds) = match outcome {
                    Ok(()) => (
                        format!("Picked {count} item(s)"),
                        Tone::Success,
                        banner::SHORT,
                    ),
                    Err(_) => ("Pick failed".to_string(), Tone::Error, banner::MEDIUM),
                };
                this.banner.show(text, tone, seconds, cx);
            },
        );
        cx.notify();
    }

    /// Shift+Enter: every pick, opened in turn, then the picks cleared.
    /// Picks gone from disk are skipped and flagged, and the index refreshed.
    pub(crate) fn open_all_picked(&mut self, cx: &mut Context<Self>) {
        let (present, missing): (Vec<Row>, Vec<Row>) = self
            .picked
            .items()
            .iter()
            .cloned()
            .partition(|row| Path::new(&row.path).exists());
        if !missing.is_empty() {
            self.banner.show(
                format!("{} {PICKS_MISSING}", missing.len()),
                Tone::Error,
                banner::READ,
                cx,
            );
            app_state().request_index_refresh();
        }
        for row in present {
            let usage = match row.open {
                Open::Path { usage } => usage,
                _ => continue,
            };
            match launch::open_path(
                &self.shell,
                row.path.clone(),
                Some(&row.kind),
                Some(&row.id),
            ) {
                Ok(()) => {
                    engine::record_usage(app_state(), &row.id, usage);
                }
                Err(err) => eprintln!("open {}: {err}", row.title),
            }
        }
        self.clear_picked(cx);
    }

    pub(crate) fn run_power(&mut self, run: commands::power::Run, cx: &mut Context<Self>) {
        self.power_running = true;
        bg::fetch(cx, run, |this, result, cx| {
            this.power_running = false;
            match result {
                Ok(()) => this.shell.hide(),
                Err(error) => this
                    .banner
                    .show(error.into(), Tone::Error, banner::LONG, cx),
            }
        });
    }

    // --- Confirm ---------------------------------------------------------------

    pub(crate) fn ask(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        self.close_menu();
        self.confirm = Some(confirm);
        self.confirm_seq += 1;
        // No first, so a destructive step costs one more press than a
        // double Enter. Y still answers yes in one press.
        self.confirm_yes = false;
        cx.notify();
    }

    pub(crate) fn settle_confirm(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(mut confirm) = self.confirm.take() else {
            return;
        };
        self.pressed = None;
        if yes && let Some(on_yes) = confirm.on_yes.take() {
            on_yes(self, cx);
        }
        cx.notify();
    }

    /// Ctrl+D on the trash pin: how many it holds, then the question.
    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        bg::fetch(
            cx,
            trash::count_trash_items,
            |this, count, cx| match count {
                Err(err) => this.banner.show(
                    format!("Empty {TRASH_LABEL} unavailable: {err}"),
                    Tone::Error,
                    banner::READ,
                    cx,
                ),
                Ok(0) => this.banner.show(
                    format!("{TRASH_LABEL} is already empty"),
                    Tone::Info,
                    banner::MEDIUM,
                    cx,
                ),
                Ok(count) => {
                    let items = if count == 1 { "item" } else { "items" };
                    let on_yes: OnYes = Box::new(|_, cx| {
                        bg::fetch(cx, trash::empty_trash, |this, purged, cx| {
                            match purged {
                                Ok(n) => this.banner.show(
                                    format!("Emptied {TRASH_LABEL} ({n})"),
                                    Tone::Success,
                                    banner::MEDIUM,
                                    cx,
                                ),
                                Err(err) => this.banner.show(
                                    format!("Empty {TRASH_LABEL} failed: {err}"),
                                    Tone::Error,
                                    banner::READ,
                                    cx,
                                ),
                            }
                            app_state().request_index_refresh();
                        });
                    });
                    this.ask(
                        Confirm {
                            title: format!("Empty {TRASH_LABEL}?"),
                            detail: format!("{count} {items} - deleted permanently"),
                            glyph: Some(glyphs::TRASH),
                            on_yes: Some(on_yes),
                        },
                        cx,
                    );
                }
            },
        );
    }

    /// Ctrl+Shift+H: the selected app joins `app_exclude_names`, after a
    /// question, and the config reloads so it leaves the index.
    fn hide_selected_app(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        if row.kind != "app"
            || row.path.is_empty()
            || row.is_hint()
            || !matches!(row.open, Open::Path { .. })
        {
            self.banner.show(
                "Select an app to hide".into(),
                Tone::Warning,
                banner::MEDIUM,
                cx,
            );
            return true;
        }
        let title = row.title.trim().to_string();
        let on_yes: OnYes = Box::new(move |_, cx| {
            let name = title.clone();
            bg::fetch(
                cx,
                move || hide_app(&name),
                move |this, outcome, cx| match outcome {
                    Ok(true) => this.banner.show(
                        format!("Hidden {title}"),
                        Tone::Success,
                        banner::MEDIUM,
                        cx,
                    ),
                    Ok(false) => this.banner.show(
                        format!("{title} is already hidden"),
                        Tone::Info,
                        banner::MEDIUM,
                        cx,
                    ),
                    Err(err) => this.banner.show(
                        format!("Hide app failed: {err}"),
                        Tone::Error,
                        banner::LONG,
                        cx,
                    ),
                },
            );
        });
        self.ask(
            Confirm {
                title: "Hide this app from Talaria?".into(),
                detail: format!("{} will be added to {APP_EXCLUDE_KEY}", row.title),
                glyph: None,
                on_yes: Some(on_yes),
            },
            cx,
        );
        true
    }

    // --- Row actions and the menu --------------------------------------------

    fn close_menu(&mut self) {
        self.menu_token += 1;
        self.menu = None;
    }

    fn move_menu(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu.as_mut() {
            menu.move_by(delta);
            cx.notify();
        }
        true
    }

    /// Ctrl+K or Ctrl+J: the row's verbs, resolved off the UI thread. A row
    /// with nothing to offer says so rather than showing an empty box.
    fn open_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return;
        }
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        if !actions::actionable(&row) {
            self.banner.show(
                actions::EMPTY.into(),
                Tone::Info,
                actions::MENU_BANNER_SECONDS,
                cx,
            );
            return;
        }
        self.menu_token += 1;
        let token = self.menu_token;
        let ancestors = self.levels.ancestors();
        let query = self.query(cx);
        bg::fetch(
            cx,
            move || actions::descriptors(&row, ancestors, query),
            move |this, items, cx| {
                if this.menu_token != token {
                    return;
                }
                if items.is_empty() {
                    this.banner.show(
                        actions::EMPTY.into(),
                        Tone::Info,
                        actions::MENU_BANNER_SECONDS,
                        cx,
                    );
                    return;
                }
                this.menu = Some(Menu::new(items));
            },
        );
    }

    /// The one entry point for a menu row, by key or by click, so neither
    /// can skip the question a target asks.
    pub(crate) fn activate_menu_item(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        let Some(item) = menu.items.get(at).cloned() else {
            return;
        };
        if let Some(question) = item.confirm {
            let id = item.id;
            self.ask(
                Confirm {
                    title: if question.is_empty() {
                        CONFIRM_FALLBACK.into()
                    } else {
                        question
                    },
                    detail: item.title,
                    glyph: None,
                    on_yes: Some(Box::new(move |this, cx| this.run_action(id, cx))),
                },
                cx,
            );
            return;
        }
        // The menu stays up while the connector plans.
        if let ActionId::Plan(block_id) = item.id {
            self.ask_connector(block_id, item.title, cx);
            return;
        }
        // Closed first, so a question the action asks is not mistaken for
        // one this menu left behind.
        self.close_menu();
        self.run_action(item.id, cx);
        cx.notify();
    }

    fn run_action(&mut self, id: ActionId, cx: &mut Context<Self>) {
        match id {
            ActionId::Open => {
                self.open_selected(cx);
            }
            ActionId::RunAsAdmin => {
                self.run_as_admin(cx);
            }
            ActionId::NewInstance => {
                self.launch_new_instance(cx);
            }
            ActionId::OpenConfirmed(row_id) => {
                if let Some(row) = self.selected_row().filter(|r| r.id == row_id).cloned() {
                    self.perform_source_row(row, true, cx);
                }
            }
            ActionId::Tool(action) => {
                self.run_tool(action, cx);
            }
            ActionId::CopyPath => self.copy_selected_row(cx),
            ActionId::TogglePin => {
                if let Some(row) = self.selected_row() {
                    self.toggle_pin(row.id.clone(), row.title.clone(), cx);
                }
            }
            ActionId::Target { block_id, name } => self.run_target(block_id, name, cx),
            // Planned in `activate_menu_item`, which still has the menu.
            ActionId::Plan(_) => {}
        }
    }

    /// Perform one tool action on the selected row. The backend hides the
    /// launcher before it spawns and brings it back only when nothing
    /// started, so a failure has a window to report itself in.
    fn run_tool(&mut self, action: &'static str, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return true;
        };
        if !actions::actionable(&row) || row.path.is_empty() || !actions::applies(action, &row.kind)
        {
            return true;
        }
        let args = actions::row_args(&row, &self.levels.ancestors(), &self.query(cx));
        let is_dir = actions::is_dir(&row);
        let shell = self.shell.clone();
        bg::fetch(
            cx,
            move || tools::perform_tool_action(&shell, action, args, is_dir),
            |this, outcome, cx| {
                // An action that could not run explains itself here rather
                // than being greyed out with a tool name nobody could find.
                if let Some(reason) = outcome.and_then(|r| r.reason) {
                    this.banner
                        .show(reason, Tone::Info, actions::BANNER_SECONDS, cx);
                }
            },
        );
        true
    }

    /// Enter on a block row: what the block's `open` says, with its question
    /// asked first in the menu unless `confirmed` says it already was. Core
    /// says whether the row's own path opens.
    fn perform_source_row(&mut self, row: Row, confirmed: bool, cx: &mut Context<Self>) {
        let Some(block_id) = actions::block_id_of(&row.id).map(str::to_string) else {
            self.banner.show(
                "Couldn't tell which block this row belongs to".into(),
                Tone::Error,
                actions::BANNER_SECONDS,
                cx,
            );
            return;
        };
        let ancestors = self.levels.ancestors();
        let query = self.query(cx);
        let args = actions::row_args(&row, &ancestors, &query);
        let title = row.title.clone();
        let panel_row = row.clone();
        let shell = self.shell.clone();
        let token = self.menu_token;
        bg::fetch(
            cx,
            move || {
                if !confirmed {
                    let declared =
                        sources::source_block(actions::row_args(&row, &ancestors, &query));
                    if let Some(question) = declared.and_then(|d| d.confirm) {
                        return Performed::Asks(question);
                    }
                }
                let outcome = sources::perform_block(block_id, args, false);
                // A press counts once it lands.
                engine::record_usage_for_query(app_state(), &row.id, USAGE_EXECUTE, &query);
                if outcome.opens_path {
                    let _ =
                        launch::open_path(&shell, row.path.clone(), Some(&row.kind), Some(&row.id));
                    return Performed::Done;
                }
                match outcome.errors.into_iter().next() {
                    Some(failure) => Performed::Failed(failure),
                    None => {
                        shell.hide();
                        Performed::Done
                    }
                }
            },
            move |this, outcome, cx| match outcome {
                Performed::Failed(failure) => this.banner.show(
                    format!("{title}: {failure}"),
                    Tone::Error,
                    actions::BANNER_SECONDS,
                    cx,
                ),
                // The selection moved, or a menu came and went, while the
                // block was read.
                Performed::Asks(_)
                    if this.menu_token != token
                        || this.selected_row().is_none_or(|r| r.id != panel_row.id) =>
                {
                    this.banner.show(
                        format!("{title}: {NOT_RUN}"),
                        Tone::Info,
                        actions::BANNER_SECONDS,
                        cx,
                    );
                }
                // Asked in the confirm bar, as every other question is.
                Performed::Asks(question) => {
                    let id = ActionId::OpenConfirmed(panel_row.id);
                    this.ask(
                        Confirm {
                            title: question,
                            detail: title,
                            glyph: None,
                            on_yes: Some(Box::new(move |this, cx| this.run_action(id, cx))),
                        },
                        cx,
                    );
                }
                Performed::Done => {}
            },
        );
    }

    /// Asks the connector what the verb would do to the selected row and
    /// swaps the menu to that question.
    fn ask_connector(&mut self, block_id: String, title: String, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        // A newer verb outranks one still being planned.
        self.menu_token += 1;
        let token = self.menu_token;
        let args = actions::row_args(&row, &self.levels.ancestors(), &self.query(cx));
        bg::fetch(
            cx,
            move || sources::plan_verb(block_id, args),
            move |this, planned, cx| {
                if this.menu_token != token {
                    return;
                }
                if let Some(error) = planned.error {
                    this.close_menu();
                    this.banner
                        .show(format!("{title}: {error}"), Tone::Error, banner::LONG, cx);
                    cx.notify();
                    return;
                }
                let question = [Some(planned.title), planned.detail]
                    .into_iter()
                    .flatten()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(": ");
                let plan = planned.plan;
                this.ask(
                    Confirm {
                        title: question,
                        detail: String::new(),
                        glyph: None,
                        on_yes: Some(Box::new(move |this, cx| this.run_planned(plan, title, cx))),
                    },
                    cx,
                );
                // Yes first: the connector named exactly what will happen,
                // where a declared `confirm` string cannot.
                this.confirm_yes = true;
            },
        );
    }

    /// Runs what the user just confirmed, and says how it went.
    fn run_planned(&mut self, plan: u64, title: String, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        bg::fetch(
            cx,
            move || sources::run_verb(&row.id, plan),
            move |this, ran, cx| {
                if let Some(error) = ran.error {
                    this.banner
                        .show(format!("{title}: {error}"), Tone::Error, banner::LONG, cx);
                    return;
                }
                let text = ran.summary.unwrap_or_else(|| {
                    let state = if ran.ok { VERB_STARTED } else { VERB_FAILED };
                    format!("{title}: {state}")
                });
                let (tone, seconds) = if ran.ok {
                    (Tone::Info, actions::BANNER_SECONDS)
                } else {
                    (Tone::Warning, banner::LONG)
                };
                this.banner.show(text, tone, seconds, cx);
            },
        );
    }

    /// A `then` target against the selected row: performed, or a level to
    /// descend into when it produces rows.
    fn run_target(&mut self, block_id: String, title: String, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        let args = actions::row_args(&row, &self.levels.ancestors(), &self.query(cx));
        let shell = self.shell.clone();
        let id = block_id.clone();
        bg::fetch(
            cx,
            move || {
                let outcome = sources::perform_block(id, args, true);
                if let Some(failure) = outcome.errors.into_iter().next() {
                    return Err(failure);
                }
                if !outcome.produces_rows {
                    shell.hide();
                }
                Ok(outcome.produces_rows)
            },
            move |this, outcome, cx| match outcome {
                Err(failure) => this.banner.show(
                    format!("{title}: {failure}"),
                    Tone::Error,
                    actions::BANNER_SECONDS,
                    cx,
                ),
                // Not a failure and nothing performed: the target lists.
                Ok(true) => this.descend(block_id, title, row, cx),
                Ok(false) => {}
            },
        );
    }

    /// The command screen: one framed card under the banner slot, the
    /// sidebar and panel inside, the hint as its footer.
    fn command_screen(&mut self, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.commands.render(th, cx).into_any_element();
        let context = self.commands.entry().title;
        let hint = self.commands.hint();
        self.screen(body, context, Some(hint), None, th, cx)
    }

    /// The settings screen in the same frame, its tint share applied.
    fn settings_screen(&mut self, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut th = th.clone();
        if th.has_bg_image() {
            th.tint.alpha *= self.settings.tint_share();
        }
        let body = self
            .settings
            .render(&th, &self.update, cx)
            .into_any_element();
        let hint = self
            .settings
            .hint()
            .map(|text| Arc::<[HintItem]>::from([HintItem::Text(text)]));
        // The question's bar takes the corner while it asks.
        let float = (self.confirm.is_none())
            .then(|| self.settings.save_float(&th, cx))
            .flatten();
        self.screen(body, FOOTER_CONTEXT_SETTINGS, hint, float, &th, cx)
    }

    /// A framed screen with an optional footer action bar and floating control.
    fn screen(
        &mut self,
        body: AnyElement,
        context: &'static str,
        hint: Option<Arc<[HintItem]>>,
        float: Option<AnyElement>,
        th: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let radius = th.tile_radius();
        let clearance = if float.is_some() {
            FOOTER_FLOAT_CLEARANCE
        } else {
            0.0
        };
        // A toast floats over the card where it floats over the rows; the
        // sticky notice takes a place in the flow above the card.
        let toast = self.banner.showing_toast();
        let banner = self
            .banner
            .render(th, cx)
            .map(|banner| div().flex_1().min_w_0().child(banner));
        let (toast_card, sticky_card) = match banner {
            Some(card) if toast => (Some(toast_float(card, th)), None),
            Some(card) => (
                None,
                Some(
                    div()
                        .mx(px(theme::CONTENT_PADDING))
                        .mt(px(theme::CONTENT_PADDING))
                        .flex()
                        .child(card),
                ),
            ),
            None => (None, None),
        };
        // The focused field (the panel's box, or a row's open field) is where
        // the keys dispatch from, so this root must track that handle.
        let focus_handle = self.focus_target(cx);
        let seq = self.confirm_seq;
        let yes_focused = self.confirm_yes;
        let confirm = self
            .confirm
            .as_ref()
            .map(|confirm| confirm.render(seq, yes_focused, th, cx).into_any_element());
        div()
            .size_full()
            .font_family(th.font_family.clone())
            .text_size(px(th.font_size))
            .text_color(th.text)
            .track_focus(&focus_handle)
            .capture_key_down(cx.listener(Self::drop_stale_repeat))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .flex()
            .flex_col()
            .children(sticky_card)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .m(px(theme::CONTENT_PADDING))
                    .flex()
                    .child(
                        card(div(), th, radius)
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(div().flex_1().min_h_0().child(body))
                            .children(
                                hint.filter(|_| th.hints)
                                    .map(|items| action_bar(context, &items, clearance, th)),
                            )
                            .children(float),
                    ),
            )
            .children(toast_card)
            .children(confirm)
    }

    /// Floating, the bar is its own tile; seated (gap 0 with a
    /// query), it is the framed panel's header, flush, with a hairline
    /// under it, the inset moved into its padding so the text keeps its place.
    fn top_bar(&mut self, seated: bool, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let bar_h = theme::TOP_ROW_HEIGHT + 2.0 * theme::INPUT_PADDING_Y;
        let crumbs = self.levels.breadcrumb();
        let placeholder = if crumbs.is_empty() {
            th.placeholder.clone()
        } else {
            SharedString::default()
        };
        let strip = self.bar.render(&self.icons, th, cx);
        let bar = div()
            .map(|el| {
                if seated {
                    el.px(px(theme::ROW_INSET + theme::INPUT_PADDING_X))
                        .border_b(px(1.0))
                        .border_color(th.divider())
                } else {
                    card(el, th, th.bar_radius()).px(px(theme::INPUT_PADDING_X))
                }
            })
            .absolute()
            .left_0()
            .right_0()
            .h(px(bar_h))
            .flex()
            .items_center()
            .gap(px(theme::SEARCH_GAP))
            .text_size(px(th.font_size + 1.0))
            .child(
                svg()
                    .path(glyphs::MARK)
                    .size(px(theme::SEARCH_ICON))
                    .text_color(th.accent),
            )
            .when(!crumbs.is_empty(), |el| {
                el.child(
                    muted_text(crumbs.join(BREADCRUMB_SEPARATOR), th)
                        .flex_shrink_0()
                        .text_size(px(th.font_size)),
                )
            })
            .child(
                // What they type reads in the mono face, like the rest of
                // Talaria's text that is typed or copied.
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(th.mono_family.clone())
                    .child(search_field(self.input.clone(), placeholder)),
            )
            .children(strip);

        // The bar rises in place, so its slot is fixed and the body below
        // does not move with it.
        let spawn = motion::dur(motion::SPAWN_MS);
        div()
            .relative()
            .h(px(bar_h))
            .flex_shrink_0()
            .when(!seated, |el| {
                el.mx(px(theme::CONTENT_PADDING))
                    .mt(px(theme::CONTENT_PADDING))
            })
            .child(
                bar.with_animation("top-bar", Animation::new(spawn), move |bar, t| {
                    let t = motion::curve(t);
                    bar.opacity(t.min(1.0))
                        .top(px(motion::rise(0.0, motion::SPAWN_RISE, t)))
                }),
            )
    }

    fn footer(&self, items: &[HintItem], th: &Theme) -> Div {
        action_bar(FOOTER_CONTEXT_DEFAULT, items, 0.0, th)
    }

    fn row(&self, i: usize, row: &Row, th: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.picked() == Some(i);
        let row_h = th.row_height();
        let row_pitch = th.row_pitch();
        let context = row.context.clone();
        // One line: title keeps priority and truncates only after the muted
        // context has yielded; neither can push the kind label or check out.
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(theme::ROW_NOTE_GAP))
            .child(div().min_w_0().truncate().child(row.title.clone()))
            .when(!context.is_empty(), |line| {
                line.child(
                    row_note(context, selected, th)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
            });
        let picture = rowicon::picture(
            &row.icon,
            || rowicon::request(row, ROW_ICON),
            IconStyle {
                size: ROW_ICON,
                radius: th.chip_radius() / 1.5,
                crop: true,
                glyph_size: theme::SEARCH_ICON,
                text_size: ROW_ICON * ROW_EMOJI_SCALE,
                color: th.accent,
            },
            &self.row_images,
            &self.icons,
            cx,
        );
        let row_face = div()
            .id(("row", i))
            .w_full()
            .h(px(row_h))
            .px(px(theme::ROW_PADDING_X))
            .flex()
            .items_center()
            .gap(px(theme::ROW_GAP))
            .rounded(px(th.control_radius()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_menu();
                this.selected = i;
                this.open_selected(cx);
            }))
            .child(icon_chip(picture, row.declared(), th))
            .child(text)
            .when(!row.kind_label.is_empty(), |el| {
                el.child(
                    row_note(row.kind_label.clone(), selected, th)
                        .flex_shrink_0()
                        .whitespace_nowrap(),
                )
            })
            .when(self.picked.contains(row), |el| el.child(picked::check(th)));
        // The row sits over its bottom gap so every uniform_list item has
        // height `row_pitch`, matching the selection pill and scroll maths.
        div()
            .w_full()
            .h(px(row_pitch))
            .child(row_face)
            .into_any_element()
    }

    /// What the list card shows with no rows: a history's info half, the
    /// recent hint, or two words.
    fn empty_state(&self, th: &Theme) -> Div {
        let rich = |glyph: &'static str, title: &str, body: &str, help: &str| {
            div()
                .flex_1()
                .min_h(px(EMPTY_STATE_H))
                .px(px(EMPTY_STATE_PADDING_X))
                .py(px(EMPTY_STATE_PADDING_Y))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(EMPTY_STATE_GAP))
                .text_center()
                .child(
                    svg()
                        .path(glyph)
                        .size(px(EMPTY_STATE_ICON))
                        .text_color(th.accent)
                        .opacity(0.85),
                )
                .child(
                    div()
                        .text_size(px(th.font_size + 1.0))
                        .child(SharedString::from(title.to_string())),
                )
                .child(
                    div()
                        .text_size(px(th.font_size - 1.0))
                        .text_color(th.text_secondary)
                        .child(SharedString::from(body.to_string())),
                )
                .child(
                    div()
                        .mt(px(EMPTY_STATE_GAP))
                        .max_w(px(EMPTY_HELP_MAX_W))
                        .text_size(px(th.font_size - 2.0))
                        .text_color(th.text_muted)
                        .child(SharedString::from(help.to_string())),
                )
        };
        match self.mode {
            Mode::Recent => rich(
                glyphs::HISTORY,
                "Recent files & folders",
                "Nothing recent yet",
                "Open files/folders through Talaria, or download/create some - newest activity shows here. Type rc\"word to filter.",
            ),
            _ => div()
                .h(px(EMPTY_STATE_H))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(th.font_size - 1.0))
                .text_color(th.text_muted)
                .child(NO_RESULTS),
        }
    }

    /// The results list and its action menu.
    fn results(&mut self, seated: bool, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let row_theme = th.clone();
        let launcher = cx.entity();
        let list = uniform_list("results", rows.len(), move |range, _window, cx| {
            launcher.update(cx, |this, cx| {
                range
                    .map(|i| this.row(i, &rows[i], &row_theme, cx))
                    .collect()
            })
        })
        .track_scroll(&self.scroll)
        .size_full();
        // The selection is one pill under the rows that glides between them,
        // the webview's `.results-selection`: a `Transition` carries its top,
        // and a fresh row set lands it without a slide.
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.selection_pill(th, cx))
            .child(list);

        let empty_search = self.rows.is_empty() && (!self.searching || self.no_results_shown);
        let hint_items = results_footer_items(
            self.mode,
            self.displayed_selected_row().map(|row| &row.open),
            self.levels.is_active(),
            empty_search,
        );

        let picks = (!self.mode.is_menu())
            .then(|| self.picked.strip(&self.icons, th, cx))
            .flatten();

        // One floating card: padded rows above, then a full-width action bar
        // as the card's own footer.
        let radius = th.tile_radius();
        let list_body = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(theme::ROW_INSET))
            .pt(px(theme::ROW_INSET))
            .pb(px(if th.hints {
                theme::ROW_SPACING
            } else {
                theme::ROW_INSET
            }))
            .flex()
            .flex_col()
            .gap(px(theme::ROW_SPACING))
            .children(picks)
            .map(|body| {
                if self.rows.is_empty() && self.searching && !self.no_results_shown {
                    body.child(div().flex_1())
                } else if self.rows.is_empty() {
                    body.child(self.empty_state(th)).child(div().flex_1())
                } else {
                    body.child(list)
                }
            });
        let results_card = div()
            .relative()
            .when(!seated, |el| card(el, th, radius))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list_body)
            .when(th.hints, |card| card.child(self.footer(&hint_items, th)))
            // The results rise in once when search starts.
            .with_animation(
                ("results-in", self.results_epoch),
                Animation::new(motion::dur(motion::RESULTS_IN_MS)),
                move |card, t| {
                    let t = motion::curve(t);
                    card.opacity(t)
                        .top(px(motion::rise(0.0, motion::RESULTS_IN_RISE, t)))
                },
            );
        let menu = self.menu.as_ref().map(|menu| menu.render(th, cx));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .when(!seated, |el| {
                el.mx(px(theme::CONTENT_PADDING))
                    .mt(px(th.inner_gap))
                    .mb(px(theme::CONTENT_PADDING))
                    .gap(px(th.inner_gap))
            })
            .child(results_card)
            .children(menu)
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = theme::get();
        let frame = th.frame_size();
        // Rasterize icons at the current window scale.
        let scale = window.scale_factor();
        self.icons.update(cx, |icons, _| icons.set_scale(scale));
        let content = self.content(th, window, cx);
        div().size_full().flex().justify_center().child(
            div()
                .relative()
                .flex_shrink_0()
                .w(frame.width)
                .h(frame.height)
                .child(content),
        )
    }
}

impl Launcher {
    /// The empty query outside any level.
    fn at_home(&self, cx: &App) -> bool {
        self.input.read(cx).text().is_empty() && !self.levels.is_active()
    }

    fn content(
        &mut self,
        th: Arc<Theme>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        motion::sync(th.animations, cx);
        self.prepare_backdrop(&th, window, cx);
        let home = self.at_home(cx);
        let focus_handle = self.input.read(cx).focus_handle.clone();
        if self.was_home && !home {
            self.results_epoch += 1;
        }
        self.was_home = home;

        // The field the keys go to: the panel's box while the screen is up.
        let wanted = self.focus_target(cx);
        if !wanted.is_focused(window) {
            window.focus(&wanted, cx);
        }
        if self.settings_open {
            return self.settings_screen(&th, cx).into_any_element();
        }
        if self.help.open {
            return self.help_screen(&th, cx).into_any_element();
        }
        if self.command_mode {
            return self.command_screen(&th, cx).into_any_element();
        }
        // Gap 0 with a query: the classic framed panel. The resting home
        // keeps the bar in both modes.
        let seated = !th.floating() && !home;
        let below = if home {
            div().into_any_element()
        } else {
            self.results(seated, &th, cx).into_any_element()
        };
        // A toast floats over the body just under the bar, so neither the
        // bar nor the rows move; the sticky notice stays until dismissed, so
        // it takes a place in the flow between them instead.
        let toast = self.banner.showing_toast();
        let gap = if th.floating() {
            th.inner_gap
        } else {
            theme::ROW_INSET
        };
        // Takes the row's width, or the card sizes to its text and a long
        // notice runs off the edge with its Dismiss button.
        let banner = self
            .banner
            .render(&th, cx)
            .map(|banner| div().flex_1().min_w_0().child(banner));
        let (toast_card, sticky_card) = match banner {
            Some(card) if toast => (Some(toast_float(card, &th)), None),
            Some(card) => (
                None,
                Some(
                    div()
                        .mx(px(if seated { 0.0 } else { theme::CONTENT_PADDING }))
                        .mt(px(gap))
                        .flex()
                        .child(card),
                ),
            ),
            None => (None, None),
        };
        let bar = self.top_bar(seated, &th, cx);
        let radius = th.tile_radius();
        let body = div().size_full().flex().flex_col().map(|body| {
            if seated {
                body.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .m(px(theme::CONTENT_PADDING))
                        .flex()
                        .child(
                            panel(div(), &th, radius)
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(bar)
                                .children(sticky_card)
                                .child(below),
                        ),
                )
            } else {
                body.child(bar).children(sticky_card).child(below)
            }
        });

        // gpui 0.2.2 has no element scale, and an inset in its place relayouts
        // every card each frame. Fade the window and animate the bar separately.
        let arrive = motion::dur(motion::ARRIVE_MS);

        div()
            .when(crate::probe_wanted(), |root| root.child(pace_probe()))
            .size_full()
            .font_family(th.font_family.clone())
            .text_size(px(th.font_size))
            .text_color(th.text)
            .track_focus(&focus_handle)
            .capture_key_down(cx.listener(Self::drop_stale_repeat))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .child(div().size_full().child(body).with_animation(
                "arrive",
                Animation::new(arrive),
                move |root, t| root.opacity(motion::curve(t)),
            ))
            .children(toast_card)
            .children(
                self.confirm
                    .as_ref()
                    .map(|confirm| confirm.render(self.confirm_seq, self.confirm_yes, &th, cx)),
            )
            .into_any_element()
    }
}

/// Add `name` to `app_exclude_names` and reload. `Ok(false)` when it was
/// there already.
fn hide_app(name: &str) -> Result<bool, String> {
    let current = config::get_config()
        .entries
        .into_iter()
        .find(|e| e.key == APP_EXCLUDE_KEY)
        .map(|e| e.value)
        .unwrap_or_default();
    let mut names = config_list::parse(&current);
    if names.iter().any(|n| n.trim().eq_ignore_ascii_case(name)) {
        return Ok(false);
    }
    names.push(name.to_string());
    config::set_config(vec![config::ConfigUpdate {
        key: APP_EXCLUDE_KEY.into(),
        value: config_list::render(&names),
    }])?;
    blocks::reload_engine();
    Ok(true)
}

thread_local! {
    /// The background picture for this frame's cards, set before any card
    /// is built.
    static BACKDROP: RefCell<Option<Arc<Backdrop>>> = const { RefCell::new(None) };
}

impl Launcher {
    /// The pill under the selected row: its top glides on a `Transition`
    /// when the selection moves and jumps when the rows are new, and the
    /// paint reads the list's scroll offset so it stays on its row.
    fn selection_pill(&mut self, th: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let row_h = th.row_height();
        let row_pitch = th.row_pitch();
        let transition =
            Transition::new(self.pill.clone(), motion::transition(motion::GLIDE_MS, cx))
                .with_easing(motion::curve);
        let goal = self.selected as f32;
        let fresh = self.pill_rows != self.rows_epoch;
        let moved = self.selected != self.last_selected;
        if moved {
            self.last_selected = self.selected;
        }
        let list = self.scroll.clone();
        let count = self.rows.len();
        if fresh {
            self.pill_rows = self.rows_epoch;
            transition.jump_to(goal, cx);
        }
        if moved {
            self.follow_pill.set(true);
        }
        if !fresh {
            // A new goal retargets the glide from wherever the pill is,
            // as the webview's CSS transition does: a held key makes it
            // chase the selection, never leap to it.
            transition.update(cx, |top, _| *top = goal);
        }
        let follow = self.follow_pill.clone();
        let colour = theme::hsla_of(th.selection_fill);
        let bar = theme::hsla_of(th.selection_mark);
        let radius = th.control_radius();
        let shown = self.picked().is_some();
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, _, window, cx| {
                // The list snaps a row to whole device pixels, so at 125% its
                // pitch is not the theme's: read the one it laid out with.
                let (handle, row_pitch) = {
                    let state = list.0.borrow();
                    let laid_out = state.last_item_size.map(|size| size.contents.height);
                    (
                        state.base_handle.clone(),
                        laid_out.map_or(row_pitch, |all| {
                            measured_pitch(all.into(), count, row_pitch)
                        }),
                    )
                };
                let top = *transition.evaluate(window, cx) * row_pitch;
                // The viewport keeps the whole pitch of the gliding pill in
                // view, the webview's smooth `scrollIntoView` and the macOS
                // `scrollTo` inside the glide; once the pill has landed the
                // wheel may scroll it away.
                if follow.get() {
                    let view_h = f32::from(bounds.size.height);
                    let scrolled = -f32::from(handle.offset().y);
                    let needed = scroll_offset_for_pill(top, row_pitch, scrolled, view_h);
                    if needed != scrolled {
                        handle.set_offset(point(px(0.0), px(-needed)));
                    }
                    if transition.evaluate_delta(cx) >= 1.0 {
                        follow.set(false);
                    }
                }
                if !shown {
                    return;
                }
                let offset = handle.offset().y;
                let y = (f32::from(bounds.origin.y + offset) + top).round();
                let mut quad = PaintQuad::new(Bounds::new(
                    point(bounds.origin.x, px(y)),
                    size(bounds.size.width, px(row_h)),
                ))
                .background(colour);
                quad.corner_radii = gpui::Corners::all(px(radius));
                window.paint_quad(quad);
                // The accent bar at the leading edge, as Windows 11 marks a
                // selected list item: the pill alone is a faint wash.
                let bar_y = y + (row_h - theme::SELECTION_BAR_H) / 2.0;
                let mut quad = PaintQuad::new(Bounds::new(
                    point(bounds.origin.x, px(bar_y)),
                    size(px(theme::SELECTION_BAR_W), px(theme::SELECTION_BAR_H)),
                ))
                .background(bar);
                quad.corner_radii = gpui::Corners::all(px(theme::SELECTION_BAR_W / 2.0));
                window.paint_quad(quad);
            },
        )
        .absolute()
        .inset_0()
    }

    /// The picture the cards slice this frame: the cached one, with the
    /// exact one decoded off the UI thread when the theme asks for another.
    fn prepare_backdrop(&mut self, th: &Theme, window: &Window, cx: &mut Context<Self>) {
        let key = bgimage::Key::of(th, window);
        let ready = key.as_ref().and_then(bgimage::ready);
        BACKDROP.set(ready);
        let Some(key) = key else {
            return;
        };
        // One build at a time: a slider drag would start one per step and
        // they would fight for the CPU. The finished one asks for a frame,
        // and that frame starts the build for wherever the slider is then.
        if bgimage::is_exact(&key)
            || self.backdrop_loading.is_some()
            || self.backdrop_failed.as_ref() == Some(&key)
        {
            return;
        }
        self.backdrop_loading = Some(key.clone());
        bg::fetch(
            cx,
            move || bgimage::load(key),
            |this, result, cx| {
                let key = this.backdrop_loading.take();
                match result {
                    Ok(backdrop) => {
                        if let Some(old) = bgimage::store(backdrop) {
                            cx.drop_image(old, None);
                        }
                    }
                    Err(err) => {
                        eprintln!("background image: {err}");
                        this.backdrop_failed = key;
                    }
                }
            },
        );
    }
}

/// The classic panel's face: the tint alone under a border, as
/// `.launcher-window` draws it, with the background picture over the tint.
fn panel(el: Div, th: &Theme, radius: f32) -> Div {
    el.bg(th.tint)
        .border(px(th.border_thickness))
        .border_color(th.border)
        .rounded(px(radius))
        .shadow(th.card_shadow())
        .children(backdrop_layers(radius, th))
}

/// The background picture behind a surface with corner radius.
pub(crate) fn backdrop_layers(radius: f32, th: &Theme) -> impl Iterator<Item = AnyElement> {
    BACKDROP
        .with_borrow(|b| b.clone())
        .map(|b| bgimage::layer(b, radius, th).into_any_element())
        .into_iter()
}

/// The band's leading at the hint's size.
/// The toast's place on every screen: just under the bar, over whatever
/// is below it. Occludes, or a click on it would land on the row under it.
fn toast_float(card: Div, th: &Theme) -> Deferred {
    let gap = if th.floating() {
        th.inner_gap
    } else {
        theme::ROW_INSET
    };
    let top = theme::CONTENT_PADDING + theme::TOP_ROW_HEIGHT + 2.0 * theme::INPUT_PADDING_Y + gap;
    deferred(
        div()
            .occlude()
            .absolute()
            .top(px(top))
            .left(px(theme::CONTENT_PADDING))
            .right(px(theme::CONTENT_PADDING))
            .flex()
            .child(card),
    )
}

fn results_footer_items(
    mode: Mode,
    selected: Option<&Open>,
    in_level: bool,
    empty_search: bool,
) -> Vec<HintItem> {
    if in_level {
        return HINT_LEVEL.items().to_vec();
    }
    if empty_search && mode == Mode::Search {
        return HINT_EMPTY.items().to_vec();
    }
    if matches!(mode, Mode::Search | Mode::Recent) {
        let mut items = Vec::with_capacity(2);
        if let Some(open) = selected {
            items.push(HintItem::Action {
                key: "Enter".into(),
                label: open.verb().into(),
            });
        }
        items.extend(mode.hint().iter().cloned());
        return items;
    }
    mode.hint().to_vec()
}

/// The bottom action bar shared by the results card and the full-card screens:
/// muted mark and context on the left, right-aligned key caps and labels on
/// the right, with a hairline between the primary action and the rest.
fn action_bar(context: &'static str, items: &[HintItem], right_clearance: f32, th: &Theme) -> Div {
    let label_size = (th.font_size - FOOTER_LABEL_SIZE_STEP).max(FOOTER_MIN_FONT);
    let label_line_h = label_size * theme::LABEL_LINE_HEIGHT;
    let left = div()
        .flex()
        .items_center()
        .gap(px(FOOTER_BRAND_GAP))
        .flex_shrink_0()
        .child(
            svg()
                .path(glyphs::MARK)
                .size(px(FOOTER_MARK))
                .text_color(th.text_muted),
        )
        .child(
            div()
                .text_size(px(label_size))
                .line_height(px(label_line_h))
                .text_color(th.text_muted)
                .whitespace_nowrap()
                .child(context),
        );

    let split_after_primary =
        items.len() > 1 && matches!(items.first(), Some(HintItem::Action { .. }));
    let mut actions: Vec<AnyElement> =
        Vec::with_capacity(items.len() + usize::from(split_after_primary));
    for (i, item) in items.iter().enumerate() {
        if i == 1 && split_after_primary {
            actions.push(
                div()
                    .w(px(1.0))
                    .h(px(FOOTER_DIVIDER_H))
                    .flex_shrink_0()
                    .bg(th.border)
                    .into_any_element(),
            );
        }
        let el = match item {
            HintItem::Action { key, label } => div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(FOOTER_CAP_GAP))
                .child(footer_key_cap(key.clone(), th))
                .child(
                    div()
                        .text_size(px(label_size))
                        .line_height(px(label_line_h))
                        .text_color(th.text_muted)
                        .whitespace_nowrap()
                        .child(label.clone()),
                ),
            // Short notes beside key caps stay on one line; a lone note
            // (a settings hint) may be long, so it truncates instead.
            HintItem::Text(text) => div()
                .when(items.len() > 1, |el| el.flex_shrink_0().whitespace_nowrap())
                .when(items.len() <= 1, |el| el.min_w_0().truncate())
                .text_size(px(label_size))
                .line_height(px(label_line_h))
                .text_color(th.text_muted)
                .child(text.clone()),
        };
        actions.push(el.into_any_element());
    }

    div()
        .w_full()
        .flex_shrink_0()
        .border_t(px(1.0))
        .border_color(th.border)
        .pl(px(FOOTER_PADDING_X))
        .pr(px(FOOTER_PADDING_X + right_clearance))
        .py(px(theme::FOOTER_PADDING_Y))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(FOOTER_GAP))
        .child(left)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(FOOTER_ACTION_GAP))
                .children(actions),
        )
}

fn footer_key_cap(key: SharedString, th: &Theme) -> Div {
    let size = (th.font_size - FOOTER_KEY_SIZE_STEP).max(FOOTER_MIN_FONT);
    div()
        .px(px(FOOTER_KEY_PADDING_X))
        .py(px(FOOTER_KEY_PADDING_Y))
        .rounded(px(th.chip_radius() / FOOTER_KEY_RADIUS_DIV))
        .bg(th.key_fill())
        .border(px(1.0))
        .border_color(th.border)
        .font_family(th.mono_family.clone())
        .text_size(px(size))
        .line_height(px(size * theme::LABEL_LINE_HEIGHT))
        .text_color(th.text_secondary)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(key)
}

/// The card face shared by the bar, the tiles and the results card,
/// with its slice of the background picture under whatever the caller adds.
fn card(el: Div, th: &Theme, radius: f32) -> Div {
    el.bg(th.card_face())
        .border(px(th.border_thickness))
        .border_color(th.border)
        .rounded(px(radius))
        .shadow(th.card_shadow())
        .children(backdrop_layers(radius, th))
}

fn muted_text(text: impl Into<SharedString>, th: &Theme) -> Div {
    div()
        .text_size(px(th.font_size - 1.0))
        .text_color(th.text_muted)
        .child(text.into())
}

/// A row's context line or kind label: muted, but in the secondary tone on
/// the selected row, where the faint tone loses contrast over the selection.
fn row_note(text: impl Into<SharedString>, selected: bool, th: &Theme) -> Div {
    muted_text(text, th).when(selected, |el| el.text_color(th.text_secondary))
}

/// One row's share of the list's laid out height, or the theme's pitch before
/// there is one.
fn measured_pitch(contents: f32, count: usize, fallback: f32) -> f32 {
    if contents > 0.0 && count > 0 {
        contents / count as f32
    } else {
        fallback
    }
}

/// Keep the gliding selection pill's full pitch inside the list viewport.
fn scroll_offset_for_pill(top: f32, row_pitch: f32, scrolled: f32, view_h: f32) -> f32 {
    if top < scrolled {
        top
    } else if top + row_pitch > scrolled + view_h {
        top + row_pitch - view_h
    } else {
        scrolled
    }
    .max(0.0)
}

/// The icon's box. A row the user declared gets a tinted tile with a ring
/// around its icon, as the webview and macOS mark the user's own entries
/// apart from what Talaria found.
fn icon_chip(picture: AnyElement, declared: bool, th: &Theme) -> Div {
    let picture = if declared {
        th.declared(div())
            .size(px(ROW_ICON + 2.0 * DECLARED_PAD))
            .rounded(px(th.chip_radius()))
            .flex()
            .items_center()
            .justify_center()
            .child(picture)
            .into_any_element()
    } else {
        picture
    };
    div()
        .size(px(theme::ICON_CHIP))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(picture)
}

/// The digit a number key names, None past `DIGIT_KEYS`.
fn digit_key(key: &str) -> Option<u8> {
    key.parse().ok().filter(|d| DIGIT_KEYS.contains(d))
}

/// Files and folders go out in every form at once, so a file manager pastes
/// the items and a text field pastes the paths.
fn files_write(paths: Vec<String>) -> clipwrite::Write {
    Box::new(move || files::copy_files_to_clipboard(&paths))
}

/// A repeating animation on an invisible element, one timestamp per frame,
/// so tools/pace.sh can read steady-state pacing without the entrance in it.
fn pace_probe() -> impl IntoElement {
    div().absolute().size(px(1.0)).with_animation(
        "pace-probe",
        Animation::new(Duration::from_secs(1)).repeat(),
        |probe, t| {
            let micros = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_micros())
                .unwrap_or(0);
            eprintln!("probe {micros} t={t:.3}");
            probe.opacity(t)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_number_keys_one_to_nine_name_a_digit() {
        assert_eq!(digit_key("9"), Some(9));
        assert_eq!(digit_key("0"), None);
        assert_eq!(digit_key("a"), None);
    }

    #[test]
    fn query_freshness_marks_prior_rows_stale_until_the_new_query_lands() {
        let mut freshness = QueryFreshness::default();
        assert!(!freshness.is_stale());

        let (v1, q1) = freshness.begin(true);
        assert!(freshness.is_stale());
        assert!(freshness.accepts(v1));

        freshness.publish(q1);
        assert!(!freshness.is_stale());

        // A background index refresh re-runs the same query without making the
        // already-matching rows stale.
        let (v2, q2) = freshness.begin(false);
        assert!(!freshness.is_stale());
        assert!(!freshness.accepts(v1));
        assert!(freshness.accepts(v2));
        assert_eq!(q2, q1);

        // Typing a new query marks prior rows stale until that query finishes,
        // even if an index refresh interrupts before it completes.
        let (v3, q3) = freshness.begin(true);
        assert!(freshness.is_stale());
        let (v4, q4) = freshness.begin(false);
        assert!(!freshness.accepts(v3));
        assert!(freshness.accepts(v4));
        assert_eq!(q4, q3);
        assert!(freshness.is_stale());

        freshness.publish(q4);
        assert!(!freshness.is_stale());
    }

    #[test]
    fn search_footer_prepends_primary_action_when_a_row_is_selected() {
        let open_path = Open::Path { usage: "open_app" };
        let items = results_footer_items(Mode::Search, Some(&open_path), false, false);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            HintItem::Action {
                key: "Enter".into(),
                label: "Open".into(),
            }
        );
        assert!(matches!(
            &items[1],
            HintItem::Action { label, .. } if label.as_ref() == "Actions"
        ));

        let calc = Open::Calc { raw: "42".into() };
        let items = results_footer_items(Mode::Search, Some(&calc), false, false);
        assert_eq!(
            items[0],
            HintItem::Action {
                key: "Enter".into(),
                label: "Copy".into(),
            }
        );

        let no_row = results_footer_items(Mode::Search, None, false, false);
        assert_eq!(no_row.len(), 1);
        assert!(matches!(
            &no_row[0],
            HintItem::Action { label, .. } if label.as_ref() == "Actions"
        ));

        let empty = results_footer_items(Mode::Search, None, false, true);
        assert_eq!(empty[0], HintItem::Text("No match".into()));

        let level = results_footer_items(Mode::Search, Some(&open_path), true, false);
        assert!(matches!(
            &level[0],
            HintItem::Action { label, .. } if label.as_ref() == "Actions"
        ));
        assert!(matches!(
            &level[1],
            HintItem::Action { label, .. } if label.as_ref() == "Back"
        ));
    }

    #[test]
    fn the_pill_uses_the_pitch_the_list_laid_out() {
        // 38 px at 125% is 47.5 device pixels; the list snaps it to 47.
        let snapped = 47.0 / 1.25;
        let pitch = measured_pitch(snapped * 13.0, 13, theme::ROW_PITCH);
        assert!((pitch - snapped).abs() < 0.001);
        assert_eq!(measured_pitch(0.0, 13, 38.0), 38.0);
        assert_eq!(measured_pitch(500.0, 0, 38.0), 38.0);
    }

    #[test]
    fn scroll_offset_for_pill_keeps_selected_pitch_in_view() {
        let pitch = theme::ROW_PITCH;
        let view_h = pitch * 8.0;

        // Already inside the viewport: stay put.
        assert_eq!(scroll_offset_for_pill(pitch * 3.0, pitch, 0.0, view_h), 0.0);
        // Below the viewport: scroll just enough to fit the full pitch.
        assert_eq!(
            scroll_offset_for_pill(pitch * 9.0, pitch, 0.0, view_h),
            pitch * 2.0
        );
        // Above the viewport: scroll up to the pill's top.
        assert_eq!(
            scroll_offset_for_pill(pitch * 2.0, pitch, pitch * 5.0, view_h),
            pitch * 2.0
        );
        // Never scrolls above zero.
        assert_eq!(scroll_offset_for_pill(-4.0, pitch, 10.0, view_h), 0.0);

        // Scales cleanly when a larger font increases row pitch.
        let large_pitch = 54.0;
        assert_eq!(
            scroll_offset_for_pill(large_pitch * 6.0, large_pitch, 0.0, 300.0),
            large_pitch * 7.0 - 300.0
        );
    }
}
