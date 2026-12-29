//! The one list of keys behind the help screen, Settings > Shortcuts and
//! the footer hints. The macOS `ShortcutCatalog`. A row with a `bindings`
//! definition shows its live chord; `keys` is the default.

use std::sync::{Arc, LazyLock, Mutex};

use gpui::prelude::*;
use gpui::{Div, SharedString, div, px};

use crate::bindings;
use crate::modes::{self, REGULAR_COMMANDS};
use crate::theme::Theme;

/// One documented shortcut; hints and config keys bind to `id`.
pub struct Entry {
    pub id: &'static str,
    pub keys: String,
    pub action: String,
}

impl Entry {
    fn new(id: &'static str, keys: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            id,
            keys: keys.into(),
            action: action.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    Main,
    Prefixes,
    Command,
}

impl Topic {
    pub const ALL: [Topic; 3] = [Topic::Main, Topic::Prefixes, Topic::Command];

    pub fn label(self) -> &'static str {
        match self {
            Topic::Main => "Main",
            Topic::Prefixes => "Prefixes",
            Topic::Command => "Command",
        }
    }
}

/// One titled block; the title is the identity.
pub struct Group {
    pub title: &'static str,
    pub topic: Topic,
    pub entries: Vec<Entry>,
}

pub const TOGGLE_LAUNCHER: &str = "global.toggleLauncher";
pub const OPEN_PICKED: &str = "main.openPicked";
pub const COPY: &str = "main.copy";
pub const PASTE: &str = "main.paste";
pub const TRASH: &str = "main.trash";
pub const PICK: &str = "main.pick";
pub const CLEAR_PICKS: &str = "main.clearPicks";
pub const MOVE_ARROWS: &str = "main.moveArrows";
pub const ACTIONS: &str = "main.actions";
pub const EDIT: &str = "main.edit";
pub const TERMINAL: &str = "main.terminal";
pub const REVEAL: &str = "main.reveal";
pub const RUN_AS_ADMIN: &str = "main.runAsAdmin";
pub const NEW_INSTANCE: &str = "main.newInstance";
pub const WEB_SEARCH: &str = "main.webSearch";
pub const APPS_FOCUS: &str = "apps.focus";
pub const COMMAND_MODE: &str = "main.commandMode";
pub const CLIPBOARD: &str = "main.clipboard";
pub const SETTINGS: &str = "view.settings";
pub const RELOAD_CONFIG: &str = "view.reloadConfig";
pub const HIDE_APP: &str = "main.hideApp";
pub const HELP: &str = "main.help";
pub const BACK: &str = "main.back";
pub const COMMAND_BACK: &str = "command.back";
pub const SPEED_RERUN: &str = "speed.rerun";
pub const SPEED_COPY: &str = "speed.copySummary";
pub const SPEED_RESULT: &str = "speed.openResult";
pub const CALC_EVALUATE: &str = "calc.evaluate";

const BIN_NAME: &str = "Recycle Bin";

pub const TOGGLE_LAUNCHER_KEYS: &str = "Alt+Space";

static CATALOG: LazyLock<Vec<Group>> = LazyLock::new(build);

pub fn groups() -> &'static [Group] {
    &CATALOG
}

pub fn groups_for(topic: Topic) -> impl Iterator<Item = &'static Group> {
    groups().iter().filter(move |g| g.topic == topic)
}

pub fn entry(id: &str) -> Option<&'static Entry> {
    groups()
        .iter()
        .flat_map(|g| &g.entries)
        .find(|e| e.id == id)
}

/// The keys a row is on now.
pub fn keys(id: &str) -> String {
    let bindings = bindings::get();
    if id == TOGGLE_LAUNCHER {
        return bindings.launcher.clone();
    }
    bindings
        .display(id)
        .unwrap_or_else(|| entry(id).map_or_else(|| id.to_string(), |e| e.keys.clone()))
}

/// The primary key a row is on now: the first chord when a binding lists
/// alternatives (so `Ctrl+K / Ctrl+J` reads as `Ctrl+K`).
pub fn primary_keys(id: &str) -> String {
    let bindings = bindings::get();
    if id == TOGGLE_LAUNCHER {
        return bindings.launcher.clone();
    }
    bindings
        .primary_display(id)
        .unwrap_or_else(|| entry(id).map_or_else(|| id.to_string(), |e| e.keys.clone()))
}

fn build() -> Vec<Group> {
    let command_names: Vec<String> = REGULAR_COMMANDS
        .iter()
        .map(|e| crate::modes::command_label(e.id))
        .collect();
    vec![
        Group {
            title: "Global",
            topic: Topic::Main,
            entries: vec![
                Entry::new(
                    TOGGLE_LAUNCHER,
                    TOGGLE_LAUNCHER_KEYS,
                    "Show or hide Talaria from any app",
                ),
                Entry::new(
                    "global.quit",
                    "Alt+Shift+Q",
                    "Quit Talaria for good - Esc and the toggle only hide it",
                ),
            ],
        },
        Group {
            title: "Main",
            topic: Topic::Main,
            entries: vec![
                Entry::new("main.open", "Enter", "Open selected app/file/folder"),
                Entry::new(
                    OPEN_PICKED,
                    "Shift+Enter",
                    "Open all picked files/folders at once",
                ),
                Entry::new(
                    COPY,
                    "Ctrl+C",
                    "Copy the selected file/folder: paste it as a file in a file manager, as its path anywhere else",
                ),
                Entry::new(
                    PASTE,
                    "Ctrl+I",
                    "Paste the selected file/folder, or every pick, into the app you came from",
                ),
                Entry::new(
                    TRASH,
                    "Ctrl+D",
                    format!(
                        "Move selected file/folder to {BIN_NAME}; on the {BIN_NAME} pin, confirm Y/N to empty"
                    ),
                ),
                Entry::new(PICK, "Ctrl+P", "Pick / unpick item (multi-select copy)"),
                Entry::new(CLEAR_PICKS, "Ctrl+Shift+P", "Clear all picks"),
                Entry::new(
                    "main.moveTab",
                    "Tab / Shift+Tab",
                    "Select next / previous result",
                ),
                Entry::new(MOVE_ARROWS, "Up / Down", "Move selection"),
                Entry::new(
                    APPS_FOCUS,
                    "Alt+1..9",
                    "Open or focus a pinned app by its badge number",
                ),
                Entry::new(
                    ACTIONS,
                    "Ctrl+K / Ctrl+J",
                    "Show the selected result's actions; inside it, Ctrl+J / Ctrl+K move, Esc closes",
                ),
                Entry::new(
                    EDIT,
                    "Ctrl+E",
                    "Edit selected file/folder in your preferred editor",
                ),
                Entry::new(
                    TERMINAL,
                    "Ctrl+T",
                    "Open a terminal at the selected file/folder",
                ),
                Entry::new(REVEAL, "Ctrl+F", "Reveal selected item in file manager"),
                Entry::new(
                    RUN_AS_ADMIN,
                    "Ctrl+Shift+Enter",
                    "Run selected app or script as administrator",
                ),
                Entry::new(
                    NEW_INSTANCE,
                    "Ctrl+N",
                    "Launch the selected app again instead of focusing its window",
                ),
                Entry::new(WEB_SEARCH, "Ctrl+Enter", "Search query on the web"),
                Entry::new(COMMAND_MODE, "Ctrl+/", "Enter command mode"),
                Entry::new(CLIPBOARD, "Ctrl+Shift+V", "Open clipboard history"),
                Entry::new(
                    "main.commandJump",
                    ":cmd",
                    "Jump to a command from home (e.g. :calc 2+2, :sys)",
                ),
                Entry::new(
                    SETTINGS,
                    "Ctrl+, / Ctrl+Shift+,",
                    "Open/close settings panel",
                ),
                Entry::new(RELOAD_CONFIG, "Ctrl+Shift+;", "Reload .talaria/config"),
                Entry::new(
                    HIDE_APP,
                    "Ctrl+Shift+H",
                    "Hide the selected app from Talaria",
                ),
                Entry::new(HELP, "Ctrl+H", "Toggle the help screen"),
                Entry::new(BACK, "Esc", "Close help / back / hide launcher"),
            ],
        },
        Group {
            title: "Pinned apps",
            topic: Topic::Main,
            entries: vec![
                Entry::new(
                    "apps.click",
                    "Click icon",
                    "Open or focus the pinned app under the pointer",
                ),
                Entry::new(
                    "apps.strip",
                    "Settings > Appearance",
                    "Show pinned apps, the first line of a script, or nothing",
                ),
            ],
        },
        Group {
            title: "Query prefixes",
            topic: Topic::Prefixes,
            entries: std::iter::once(Entry::new(
                "prefix.browse",
                "\"",
                "Browse all prefixes: type a letter to filter, Enter to pick",
            ))
            .chain(
                modes::prefix_entries().map(|(prefix, arg, description)| Entry {
                    id: prefix,
                    keys: format!("{prefix}{arg}"),
                    action: description.to_string(),
                }),
            )
            .collect(),
        },
        Group {
            title: "Command mode",
            topic: Topic::Command,
            entries: vec![
                Entry::new(
                    "command.browse",
                    ":",
                    "Browse all commands: type to filter, Enter to run",
                ),
                Entry::new(
                    "command.jump",
                    ":cmd args",
                    "Jump straight into a command, e.g. :calc 2+2",
                ),
                Entry::new("command.switchArrows", "Up / Down", "Switch command"),
                Entry::new("command.switchTab", "Tab / Shift+Tab", "Switch command"),
                Entry::new(
                    "command.switchByIndex",
                    format!("Ctrl+1..{}", REGULAR_COMMANDS.len()),
                    format!("Switch directly to {}", command_names.join(", ")),
                ),
                Entry::new(COMMAND_BACK, "Esc", "Back to the app list"),
            ],
        },
        Group {
            title: "Speed and Calc panels",
            topic: Topic::Command,
            entries: vec![
                Entry::new(SPEED_RERUN, "R", "Run the test again inside :speed"),
                Entry::new(SPEED_COPY, "Ctrl+C", "Copy the finished speed test summary"),
                Entry::new(
                    SPEED_RESULT,
                    "Enter",
                    "Open the speed test result in your browser",
                ),
                Entry::new(CALC_EVALUATE, "Enter", "Copy the result inside :calc"),
            ],
        },
        Group {
            title: "Clipboard history",
            topic: Topic::Command,
            entries: vec![
                Entry::new(
                    "clip.paste",
                    "Enter",
                    "Paste the selected clip, or all marked clips in the order you copied them; images go as files",
                ),
                Entry::new(
                    "clip.pastePictures",
                    "Ctrl+Shift+I",
                    "Paste images as pictures, one after another, for apps that take no files",
                ),
                Entry::new("clip.mark", "Ctrl+P", "Mark or unmark the selected clip"),
                Entry::new(
                    "clip.markRun",
                    "Shift+Up / Shift+Down",
                    "Mark a run of clips",
                ),
                Entry::new(
                    "clip.markImages",
                    "Ctrl+1..9",
                    "Mark that many of the newest images",
                ),
                Entry::new("clip.copy", "Ctrl+C", "Copy without pasting"),
                Entry::new(
                    "clip.delete",
                    "Ctrl+Delete",
                    "Delete the selected or marked clips",
                ),
                Entry::new(
                    "clip.clear",
                    "Ctrl+Shift+Delete",
                    "Delete the whole history",
                ),
                Entry::new("clip.pause", "Ctrl+S", "Pause or resume keeping new copies"),
            ],
        },
    ]
}

// --- Hints -----------------------------------------------------------------------

/// One `Key: Label` of a footer hint; an `Id` spells its key from the catalog.
pub enum Piece {
    Id(&'static str, &'static str),
    Key(&'static str, &'static str),
    Text(&'static str),
}

/// One resolved item for the action bar footer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HintItem {
    Action {
        key: SharedString,
        label: SharedString,
    },
    Text(SharedString),
}

pub const HINT_SEP: &str = " \u{2022} ";

fn hint(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Id(id, label) => format!("{}: {label}", keys(id)),
            Piece::Key(keys, label) => format!("{keys}: {label}"),
            Piece::Text(text) => (*text).to_string(),
        })
        .collect::<Vec<_>>()
        .join(HINT_SEP)
}

fn hint_items(pieces: &[Piece]) -> Arc<[HintItem]> {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Id(id, label) => HintItem::Action {
                key: primary_keys(id).into(),
                label: (*label).into(),
            },
            Piece::Key(keys, label) => HintItem::Action {
                key: (*keys).into(),
                label: (*label).into(),
            },
            Piece::Text(text) => HintItem::Text((*text).into()),
        })
        .collect()
}

struct CachedHint {
    revision: u64,
    text: SharedString,
    items: Arc<[HintItem]>,
}

/// A footer line, built again after a rebind.
pub struct Hint {
    pieces: &'static [Piece],
    cache: Mutex<Option<CachedHint>>,
}

impl Hint {
    pub const fn new(pieces: &'static [Piece]) -> Self {
        Self {
            pieces,
            cache: Mutex::new(None),
        }
    }

    fn resolve(&self) -> (SharedString, Arc<[HintItem]>) {
        let revision = bindings::revision();
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(built) = &*cache
            && built.revision == revision
        {
            return (built.text.clone(), Arc::clone(&built.items));
        }
        let text: SharedString = hint(self.pieces).into();
        let items = hint_items(self.pieces);
        *cache = Some(CachedHint {
            revision,
            text: text.clone(),
            items: Arc::clone(&items),
        });
        (text, items)
    }

    pub fn text(&self) -> SharedString {
        self.resolve().0
    }

    pub fn items(&self) -> Arc<[HintItem]> {
        self.resolve().1
    }
}

// --- Render ----------------------------------------------------------------------

const SECTION_PADDING_TOP: f32 = 10.0;
const SECTION_PADDING_BOTTOM: f32 = 4.0;
const SECTION_GAP: f32 = 6.0;
const ROW_GAP: f32 = 10.0;
const ROW_PADDING_Y: f32 = 3.0;
const KEY_PADDING_X: f32 = 8.0;
const KEY_PADDING_Y: f32 = 3.0;
/// A recorder capsule's outline; the action text is inset to match it.
pub const KEY_BORDER: f32 = 1.0;
/// The macOS `keyColumnWidth`: actions line up past it.
const KEY_COLUMN_W: f32 = 170.0;
const FILTER_PADDING_X: f32 = 10.0;
const FILTER_PADDING_Y: f32 = 4.0;
const FILTER_SELECTED_ALPHA: f32 = 0.22;

/// A topic or filter capsule.
pub fn filter_capsule(label: impl Into<SharedString>, on: bool, th: &Theme) -> Div {
    div()
        .px(px(FILTER_PADDING_X))
        .py(px(FILTER_PADDING_Y))
        .rounded_full()
        .text_size(px(th.font_size - 1.0))
        .cursor_pointer()
        .map(|el| {
            if on {
                let mut wash = th.accent;
                wash.alpha = FILTER_SELECTED_ALPHA;
                el.bg(wash).text_color(th.text)
            } else {
                el.bg(th.control_fill)
                    .text_color(th.text_muted)
                    .hover(|s| s.text_color(th.text))
            }
        })
        .child(label.into())
}

pub fn section_title(title: impl Into<SharedString>, th: &Theme) -> Div {
    section_row(th).child(section_label(title, th))
}

/// The title's band, with room for a chevron and a count.
pub fn section_row(th: &Theme) -> Div {
    div()
        .pt(px(SECTION_PADDING_TOP))
        .pb(px(SECTION_PADDING_BOTTOM))
        .flex()
        .items_center()
        .gap(px(SECTION_GAP))
        .text_color(th.text_secondary)
}

pub fn section_label(title: impl Into<SharedString>, th: &Theme) -> Div {
    div()
        .text_size(px(th.font_size + 1.0))
        .text_color(th.text)
        .child(title.into())
}

pub fn key_cap(keys: impl Into<SharedString>, th: &Theme) -> Div {
    div()
        .px(px(KEY_PADDING_X))
        .py(px(KEY_PADDING_Y))
        .rounded_full()
        .bg(th.key_fill())
        .font_family(th.mono_family.clone())
        .text_size(px(th.font_size - 1.0))
        .text_color(th.text)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(keys.into())
}

pub fn row(keys: impl Into<SharedString>, action: impl Into<SharedString>, th: &Theme) -> Div {
    row_of(key_cap(keys, th), action, th)
}

/// A row around a ready key column: a recorder, or a dimmed fixed key.
pub fn row_of(keys: impl IntoElement, action: impl Into<SharedString>, th: &Theme) -> Div {
    div()
        .py(px(ROW_PADDING_Y))
        .flex()
        .items_start()
        .gap(px(ROW_GAP))
        .child(
            div()
                .min_w(px(KEY_COLUMN_W))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(ROW_GAP))
                .child(keys),
        )
        .child(
            div()
                .min_w_0()
                .pt(px(KEY_PADDING_Y + KEY_BORDER))
                .text_size(px(th.font_size - 1.0))
                .text_color(th.text_secondary)
                .child(action.into()),
        )
}

pub fn group_view(group: &Group, th: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .child(section_title(group.title, th))
        .children(
            group
                .entries
                .iter()
                .map(|e| row(keys(e.id), e.action.clone(), th)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_the_named_ones_exist() {
        let mut seen = std::collections::HashSet::new();
        for e in groups().iter().flat_map(|g| &g.entries) {
            assert!(seen.insert(e.id), "duplicate id {}", e.id);
        }
        for id in [
            ACTIONS,
            HELP,
            BACK,
            REVEAL,
            WEB_SEARCH,
            MOVE_ARROWS,
            COMMAND_BACK,
            SPEED_RERUN,
            SPEED_COPY,
            SPEED_RESULT,
            CALC_EVALUATE,
            TOGGLE_LAUNCHER,
        ] {
            assert!(entry(id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn hints_take_keys_from_the_catalog() {
        static LINE: Hint = Hint::new(&[
            Piece::Id("main.open", "Open"),
            Piece::Key("Y", "Confirm"),
            Piece::Text("No match"),
        ]);
        assert_eq!(
            LINE.text().as_ref(),
            "Enter: Open \u{2022} Y: Confirm \u{2022} No match"
        );
        assert_eq!(LINE.text(), LINE.text());
    }

    #[test]
    fn hint_items_keep_typed_pieces_and_only_first_alias() {
        static LINE: Hint = Hint::new(&[
            Piece::Id(ACTIONS, "Actions"),
            Piece::Id(MOVE_ARROWS, "Move"),
            Piece::Key("Enter", "Open"),
            Piece::Text("No match"),
        ]);
        let items = LINE.items();
        assert_eq!(items.len(), 4);
        assert_eq!(
            items[0],
            HintItem::Action {
                key: primary_keys(ACTIONS).into(),
                label: "Actions".into(),
            }
        );
        if let HintItem::Action { key, .. } = &items[0] {
            assert!(!key.contains(" / "), "unexpected alias in {key}");
        }
        assert_eq!(
            items[1],
            HintItem::Action {
                key: "Up / Down".into(),
                label: "Move".into(),
            }
        );
        assert_eq!(
            items[2],
            HintItem::Action {
                key: "Enter".into(),
                label: "Open".into(),
            }
        );
        assert_eq!(items[3], HintItem::Text("No match".into()));
    }

    #[test]
    fn every_topic_has_a_group_and_prefixes_follow_the_menu() {
        for topic in Topic::ALL {
            assert!(groups_for(topic).next().is_some());
        }
        let prefixes = groups()
            .iter()
            .find(|g| g.title == "Query prefixes")
            .unwrap();
        assert!(prefixes.entries.iter().any(|e| e.keys == "a\"word"));
    }
}
