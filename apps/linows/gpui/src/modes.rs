//! What the query's leading characters put the launcher into, and the two
//! discovery menus. One enum rather than the webview's scattered booleans;
//! the prefixes are spelled as `core/engine/src/modes.rs` spells them.

use crate::commands::power;
use crate::glyphs;
use crate::rows::Row;
use gpui::SharedString;
use linows_backend::look_engine::config::{SCORE_SUBTITLE_CONTAINS, SCORE_TITLE_CONTAINS};

use crate::shortcuts::{self, Hint, Piece};

const DISCOVERY: char = '"';
const COMMAND: char = ':';
pub const PREFIX_RECENT: &str = "rc\"";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Plain search: the engine, pinned folders, calc, URLs.
    Search,
    /// `"`: every query prefix.
    PrefixMenu,
    /// `:`: every command screen.
    CommandMenu,
    /// `rc"`: recent files and folders, scored by the engine.
    Recent,
}

impl Mode {
    /// The mode a query is in and the text after its prefix. The menus are
    /// read first since their characters overlap the prefixes.
    pub fn of(query: &str) -> (Self, &str) {
        let trimmed = query.trim_start();
        if let Some(rest) = trimmed.strip_prefix(DISCOVERY) {
            return (Self::PrefixMenu, rest);
        }
        if let Some(rest) = trimmed.strip_prefix(COMMAND) {
            return (Self::CommandMenu, rest);
        }
        if let Some(rest) = query.strip_prefix(PREFIX_RECENT) {
            return (Self::Recent, rest);
        }
        (Self::Search, query)
    }

    /// Whether Escape clears the query rather than hiding the launcher.
    pub fn is_prefixed(self) -> bool {
        self != Self::Search
    }

    /// The menus: side actions have nothing to act on.
    pub fn is_menu(self) -> bool {
        matches!(self, Self::PrefixMenu | Self::CommandMenu)
    }

    /// The footer line's per-mode hints.
    pub fn hint(self) -> SharedString {
        match self {
            Self::Search | Self::Recent => &HINT_SEARCH,
            Self::PrefixMenu => &HINT_PREFIX_MENU,
            Self::CommandMenu => &HINT_COMMAND_MENU,
        }
        .text()
    }
}

// The footer lines, their keys spelled by the catalog.
static HINT_SEARCH: Hint = Hint::new(&[
    Piece::Id(shortcuts::ACTIONS, "Actions"),
    Piece::Id(shortcuts::HELP, "Help"),
]);
static HINT_PREFIX_MENU: Hint = Hint::new(&[
    Piece::Key("Enter", "Pick prefix"),
    Piece::Id(shortcuts::MOVE_ARROWS, "Move"),
    Piece::Id(shortcuts::BACK, "Clear"),
]);
static HINT_COMMAND_MENU: Hint = Hint::new(&[
    Piece::Key("Enter", "Run command"),
    Piece::Id(shortcuts::MOVE_ARROWS, "Move"),
    Piece::Id(shortcuts::BACK, "Clear"),
]);

/// The `"` menu's prefixes as `(prefix, argument, description)`, for the
/// shortcut catalog.
pub fn prefix_entries() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    PREFIX_ENTRIES
        .iter()
        .map(|e| (e.prefix, e.arg_hint, e.description))
}

/// One `"` menu row: the prefix, what goes after it, and what it does.
struct PrefixEntry {
    prefix: &'static str,
    arg_hint: &'static str,
    description: &'static str,
}

const PREFIX_ENTRIES: &[PrefixEntry] = &[
    PrefixEntry {
        prefix: "a\"",
        arg_hint: "word",
        description: "Apps only",
    },
    PrefixEntry {
        prefix: "f\"",
        arg_hint: "word",
        description: "Files only",
    },
    PrefixEntry {
        prefix: "d\"",
        arg_hint: "word",
        description: "Folders only",
    },
    PrefixEntry {
        prefix: PREFIX_RECENT,
        arg_hint: "word",
        description: "Recent files/folders, newest first (optional filter)",
    },
    PrefixEntry {
        prefix: "r\"",
        arg_hint: "pattern",
        description: "Regex search",
    },
];

/// One `:` menu row. Catalog order is the Ctrl+N mapping on the command
/// screens, as the macOS `commandDefinitions`.
pub struct CommandEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub aliases: &'static [&'static str],
    pub detail: &'static str,
    pub glyph: &'static str,
    pub(crate) power: Option<power::Action>,
}

pub const COMMAND_ENTRIES: &[CommandEntry] = &[
    CommandEntry {
        id: "calc",
        title: "Calculator",
        aliases: &["math"],
        detail: "Evaluate math expression",
        glyph: glyphs::CALC,
        power: None,
    },
    CommandEntry {
        id: "speed",
        title: "Speed Test",
        aliases: &["internet speed"],
        detail: "Measure internet download, upload, and latency",
        glyph: glyphs::GAUGE,
        power: None,
    },
    CommandEntry {
        id: "shell",
        title: "Shell",
        aliases: &["terminal"],
        detail: "Run a shell command",
        glyph: glyphs::TERMINAL,
        power: None,
    },
    CommandEntry {
        id: "sys",
        title: "System Information",
        aliases: &["system info"],
        detail: "Show system information",
        glyph: glyphs::INFO,
        power: None,
    },
    // Notes opens from the typed command catalog.
    CommandEntry {
        id: "note",
        title: "Notes",
        aliases: &[],
        detail: "Quick plain-text notes",
        glyph: glyphs::FILE,
        power: None,
    },
    power::LOCK,
    power::SLEEP,
    power::HIBERNATE,
    power::SIGNOUT,
    power::RESTART,
    power::SHUTDOWN,
];

/// The four panels available from Ctrl+/ and its sidebar.
pub const REGULAR_COMMANDS: &[CommandEntry] = COMMAND_ENTRIES.split_at(4).0;

/// The `"` menu, narrowed by what follows the quote. A substring of the
/// prefix, its display form or its description, so `"folder` finds `d"`.
pub fn prefix_rows(filter: &str) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    let entries: Vec<&PrefixEntry> = PREFIX_ENTRIES
        .iter()
        .filter(|e| {
            filter.is_empty()
                || e.prefix.to_lowercase().contains(&filter)
                || format!("{}{}", e.prefix, e.arg_hint)
                    .to_lowercase()
                    .contains(&filter)
                || e.description.to_lowercase().contains(&filter)
        })
        .collect();
    let count = entries.len() as i64;
    entries
        .into_iter()
        .enumerate()
        .map(|(i, e)| Row::prefix_hint(e.prefix, e.arg_hint, e.description, count - i as i64))
        .collect()
}

/// The `:` menu: match command names and descriptions.
pub fn command_rows(filter: &str) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    let entries: Vec<&CommandEntry> = COMMAND_ENTRIES
        .iter()
        .filter(|e| {
            filter.is_empty() || e.id.contains(&filter) || e.detail.to_lowercase().contains(&filter)
        })
        .collect();
    let count = entries.len() as i64;
    entries
        .into_iter()
        .enumerate()
        .map(|(i, e)| Row::command_hint(e.id, e.detail, e.glyph, count - i as i64))
        .collect()
}

/// Built-in commands in plain search, scored against indexed names.
pub fn search_command_rows(query: &str) -> Vec<Row> {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return Vec::new();
    }

    let mut rows: Vec<_> = COMMAND_ENTRIES
        .iter()
        .filter_map(|entry| {
            let title = entry.title.to_ascii_lowercase();
            // Use the same name bonuses as ranked index results. Apps keep
            // their kind and usage boosts; aliases start at the subtitle score.
            let score = [entry.id, title.as_str()]
                .into_iter()
                .map(|name| (name, SCORE_TITLE_CONTAINS))
                .chain(
                    entry
                        .aliases
                        .iter()
                        .map(|&alias| (alias, SCORE_SUBTITLE_CONTAINS)),
                )
                .filter_map(|(name, base)| {
                    if name == query {
                        Some(base + 200 + 500)
                    } else if name.starts_with(&query) {
                        Some(base + 200)
                    } else {
                        None
                    }
                })
                .max()?;
            Some(Row::search_command(entry, score))
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.score));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_resolve_to_their_modes() {
        assert_eq!(Mode::of("firefox"), (Mode::Search, "firefox"));
        assert_eq!(Mode::of("\"fold"), (Mode::PrefixMenu, "fold"));
        assert_eq!(Mode::of(":ki"), (Mode::CommandMenu, "ki"));
        assert_eq!(Mode::of("rc\""), (Mode::Recent, ""));
    }

    #[test]
    fn the_prefix_menu_finds_by_intent() {
        let rows = prefix_rows("folder");
        assert_eq!(rows.len(), 2, "d\" and rc\" both mention folders");
        assert!(rows[0].title.starts_with("d\""));
        assert_eq!(prefix_rows("").len(), PREFIX_ENTRIES.len());
    }

    #[test]
    fn plain_search_matches_command_names_and_aliases() {
        for (query, id, title) in [
            ("speed", "speed", "Speed Test"),
            (" Speed Test ", "speed", "Speed Test"),
            ("internet speed", "speed", "Speed Test"),
            ("note", "note", "Notes"),
            ("shut", "shutdown", "Shut Down"),
            ("power off", "shutdown", "Shut Down"),
            ("log off", "signout", "Sign Out"),
        ] {
            let rows = search_command_rows(query);
            assert_eq!(rows.len(), 1, "{query}");
            assert_eq!(rows[0].title, title);
            assert!(matches!(&rows[0].open, crate::rows::Open::Command(command) if command == id));
        }
        assert!(search_command_rows("xyz").is_empty());
        assert!(search_command_rows("").is_empty());
    }

    #[test]
    fn the_command_menu_matches_details() {
        let rows = command_rows("latency");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "speed");
    }
}
