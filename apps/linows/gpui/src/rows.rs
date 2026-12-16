//! What one list row is, and how the engine's results and the synthesized
//! rows (calc, URLs, pinned folders) become one. Mirrors `rowMeta` and the
//! catalog helpers of the webview, which mirror macOS `LauncherRowView`.

use std::path::PathBuf;

use linows_backend::look_calc::Calculation;
use linows_backend::look_engine::{join_path, looks_like_absolute_path, strip_home_prefix};
use linows_backend::search::SearchResult;
use linows_backend::weburl::UrlTier;

/// What Enter does with the row.
#[derive(Clone, Debug)]
pub enum Open {
    /// The backend opens it and records the usage event named here.
    Path { usage: &'static str },
    /// The browser, then the URL history.
    Url(String),
    /// The answer goes to the clipboard, as text.
    Calc { raw: String },
    /// A `"` menu row: the prefix goes into the field.
    Prefix(String),
    /// A `:` menu row: the command screen it names.
    Command(String),
    /// Talaria's Settings screen.
    Settings,
}

impl Open {
    /// The primary action verb shown in the search action bar for Enter.
    pub fn verb(&self) -> &'static str {
        match self {
            Open::Path { .. } | Open::Url(_) | Open::Settings => "Open",
            Open::Calc { .. } => "Copy",
            Open::Prefix(_) => "Pick",
            Open::Command(_) => "Run",
        }
    }
}

/// Where the row's picture comes from.
#[derive(Clone, Debug)]
pub enum Icon {
    /// The backend resolves it from the row's kind and path; a glyph stands
    /// in until it lands, and stays on a miss.
    Resolve { glyph: &'static str },
    /// A fixed glyph, for rows that are not a file (URLs, the calculator).
    Glyph(&'static str),
    /// A declared icon on disk.
    File {
        path: PathBuf,
        /// Used when the image cannot be loaded or decoded.
        fallback: Box<Icon>,
    },
    /// A declared glyph that draws as text, an emoji.
    Text(String),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// What the row is about: its parent folders, or a subtitle.
    pub context: String,
    /// What kind it is, one word in the right column. Empty for rows whose
    /// context says it.
    pub kind_label: String,
    pub path: String,
    pub score: i64,
    pub icon: Icon,
    pub open: Open,
}

pub use crate::glyphs::{
    APP as GLYPH_APP, CALC as GLYPH_CALC, FILE as GLYPH_FILE, FOLDER as GLYPH_FOLDER,
    GLOBE as GLYPH_GLOBE,
};

const WEB_URL_ID: &str = "weburl:";
const CALC_ID: &str = "calc:";
const QUICK_FOLDER_ID: &str = "quickfolder:";
const PREFIX_HINT_ID: &str = "prefixhint:";
const COMMAND_HINT_ID: &str = "cmdhint:";
pub const KIND_ACTION: &str = "action";
const IMAGE_EXTENSIONS: [&str; 8] = [
    ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".bmp", ".ico",
];
pub const WEB_URL_OPEN_SUBTITLE: &str = "Open in browser";
pub const WEB_URL_RECENT_SUBTITLE: &str = "Recently opened";
/// Pinned folders outrank everything the engine scored.
const QUICK_FOLDER_SCORE: i64 = 999_999;
const SETTINGS_SUBTITLE_PREFIXES: [&str; 2] = ["Windows Settings", "System Settings"];

fn kind_label(kind: &str) -> &str {
    match kind {
        "app" => "App",
        "file" => "File",
        "folder" => "Folder",
        "image" => "Image",
        "action" => "Action",
        other => other,
    }
}

/// Where a row lives, as Windows writes it: the last three folders of its
/// parent, with backslashes, starting from the user's folder when it is
/// inside it (`Downloads`, not `.../Users/ayush/Downloads`). Its own name is
/// already the title; where it lives is what tells ten `main.go` rows apart.
pub fn path_info(path: &str) -> String {
    static HOME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    path_info_in(
        path,
        HOME.get_or_init(linows_backend::files::get_home_dir)
            .as_deref(),
    )
}

const SHOWN_PARENTS: usize = 3;

fn path_info_in(path: &str, home: Option<&str>) -> String {
    let split = |p: &str| -> Vec<String> {
        p.split(['/', '\\'])
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut parent = split(path);
    parent.pop();
    let home = home.map(split).filter(|home| !home.is_empty());
    let inside = home.as_ref().filter(|home| {
        parent.len() >= home.len()
            && home
                .iter()
                .zip(&parent)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    });
    let (shown, root) = match inside {
        // Directly in the user's folder: its name, as Explorer shows it.
        Some(home) if parent.len() == home.len() => {
            return parent.last().cloned().unwrap_or_default();
        }
        Some(home) => (parent[home.len()..].to_vec(), false),
        None => (parent, true),
    };
    if shown.is_empty() {
        return "\\".to_string();
    }
    let cut = shown.len().saturating_sub(SHOWN_PARENTS);
    let tail = shown[cut..].join("\\");
    if cut > 0 {
        format!("…\\{tail}")
    } else if root && !tail.contains(':') {
        format!("\\{tail}")
    } else if root && shown.len() == 1 {
        format!("{tail}\\")
    } else {
        tail
    }
}

fn usage_for(kind: &str) -> &'static str {
    match kind {
        "app" => "open_app",
        "folder" => "open_folder",
        _ => "open_file",
    }
}

impl Row {
    /// From a block the user declared, as against what Talaria found.
    pub fn declared(&self) -> bool {
        crate::actions::is_source_row(&self.id)
    }

    pub fn from_engine(r: SearchResult) -> Self {
        let subtitle = r.subtitle.unwrap_or_default();
        // Before the subtitle, because core writes the kind word into it.
        let (context, label) = if r.kind == "app" {
            (String::new(), kind_label("app").to_string())
        } else if !r.path.is_empty() && (r.kind == "file" || r.kind == "folder") {
            (path_info(&r.path), kind_label(&r.kind).to_string())
        } else if let Some(prefix) = SETTINGS_SUBTITLE_PREFIXES
            .iter()
            .find(|p| subtitle.starts_with(&format!("{p} ")))
        {
            (String::new(), prefix.to_string())
        } else if !subtitle.is_empty() {
            (subtitle, String::new())
        } else {
            (String::new(), kind_label(&r.kind).to_string())
        };
        let glyph = match r.kind.as_str() {
            "folder" => GLYPH_FOLDER,
            "file" => GLYPH_FILE,
            _ => GLYPH_APP,
        };
        Self {
            open: Open::Path {
                usage: usage_for(&r.kind),
            },
            id: r.id,
            kind: r.kind,
            title: r.title,
            context,
            kind_label: label,
            path: r.path,
            score: r.score,
            icon: Icon::Resolve { glyph },
        }
    }

    /// Pinned above the results whenever the query is arithmetic. Title is
    /// the answer, context the expression it was parsed from.
    pub fn calc(expr: &str, calc: Calculation) -> Self {
        Self {
            id: format!("{CALC_ID}{}", calc.raw),
            kind: "app".into(),
            title: calc.display,
            context: format!("{expr}  \u{2022}  Enter to copy"),
            kind_label: String::new(),
            path: calc.raw.clone(),
            score: i64::MAX,
            icon: Icon::Glyph(GLYPH_CALC),
            open: Open::Calc { raw: calc.raw },
        }
    }

    /// A `"` menu row, carrying its own glyph.
    pub fn prefix_hint(prefix: &str, arg_hint: &str, description: &str, score: i64) -> Self {
        Self {
            id: format!("{PREFIX_HINT_ID}{prefix}"),
            kind: "app".into(),
            title: format!("{prefix}{arg_hint}"),
            context: description.to_string(),
            kind_label: String::new(),
            path: String::new(),
            score,
            icon: Icon::Glyph(crate::glyphs::SEARCH),
            open: Open::Prefix(prefix.to_string()),
        }
    }

    /// A `:` menu row.
    pub fn command_hint(id: &str, detail: &str, glyph: &'static str, score: i64) -> Self {
        Self {
            id: format!("{COMMAND_HINT_ID}{id}"),
            kind: "app".into(),
            title: id.to_string(),
            context: detail.to_string(),
            kind_label: String::new(),
            path: String::new(),
            score,
            icon: Icon::Glyph(glyph),
            open: Open::Command(id.to_string()),
        }
    }

    pub fn settings() -> Self {
        let mut row = Self::command_hint(
            crate::shortcuts::SETTINGS,
            "",
            crate::glyphs::SETTINGS,
            i64::MAX,
        );
        row.title = "Settings".into();
        row.kind = "command".into();
        row.kind_label = "Talaria".into();
        row.open = Open::Settings;
        row
    }

    /// A built-in command in the main search list.
    pub fn search_command(entry: &crate::modes::CommandEntry, score: i64) -> Self {
        let mut row = Self::command_hint(entry.id, entry.detail, entry.glyph, score);
        row.title = entry.title.to_string();
        row.kind = "command".into();
        row.kind_label = "Command".into();
        row
    }

    /// A copied image, named after where it came from and when, drawn as
    /// its own thumbnail.
    /// One row of a level: the producer's order is the score, Enter runs the
    /// block's verbs whatever the row carries.
    pub fn level_row(
        row: linows_backend::look_engine::sources::LevelRow,
        position: usize,
        total: usize,
        block_name: Option<&str>,
        block_icon: Option<&str>,
        home: Option<&str>,
    ) -> Self {
        let path = row.path.unwrap_or_default();
        let context = if path.is_empty() {
            row.subtitle.clone()
        } else {
            path_info(&path)
        };
        let mut out = Self {
            id: row.candidate_id,
            kind: KIND_ACTION.into(),
            title: row.title,
            context,
            kind_label: block_name.unwrap_or("Action").to_string(),
            path,
            score: (total - position) as i64,
            icon: Icon::Glyph(crate::glyphs::ZAP),
            open: Open::Path { usage: "open_file" },
        };
        // The row's own icon wins over its block's.
        out.icon = source_icon(&out, row.icon.as_deref(), block_icon, home);
        out
    }

    /// A block's row from the index: the kind label says which block, and
    /// the icon is what the block declared.
    pub fn dress_source(
        &mut self,
        block_name: Option<&str>,
        own_icon: Option<&str>,
        block_icon: Option<&str>,
        home: Option<&str>,
    ) {
        if let Some(name) = block_name {
            self.kind_label = name.to_string();
        }
        self.context = if self.path.is_empty() {
            self.context.clone()
        } else {
            path_info(&self.path)
        };
        self.icon = source_icon(self, own_icon, block_icon, home);
    }

    /// Whether the row's path is something on disk a chord can hand on. A
    /// file or folder row says so by kind; a declared row's path is where its
    /// chords act (Ctrl+F, Ctrl+T, Ctrl+C), so it counts once it is there.
    pub fn on_disk(&self) -> bool {
        match self.kind.as_str() {
            "file" | "folder" => true,
            KIND_ACTION => !self.path.is_empty() && std::path::Path::new(&self.path).exists(),
            _ => false,
        }
    }

    /// Whether the row IS the file it names: a branch row is `main`, whose
    /// path is the repo every branch shares, so that folder's icon would lie.
    pub fn is_its_path(&self) -> bool {
        self.path
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|last| last.eq_ignore_ascii_case(&self.title))
    }

    /// The kind the icon pipeline resolves by.
    pub fn icon_kind(&self) -> &str {
        &self.kind
    }

    /// Whether side actions apply: a menu row has nothing behind it.
    pub fn is_hint(&self) -> bool {
        matches!(
            self.open,
            Open::Prefix(_) | Open::Command(_) | Open::Settings
        )
    }

    /// "Open <url>": the live classification or a remembered address.
    pub fn url(url: &str, subtitle: &str, score: i64) -> Self {
        Self {
            id: format!("{WEB_URL_ID}{url}"),
            kind: "app".into(),
            title: url.to_string(),
            context: subtitle.to_string(),
            kind_label: String::new(),
            path: url.to_string(),
            score,
            icon: Icon::Glyph(GLYPH_GLOBE),
            open: Open::Url(url.to_string()),
        }
    }

    fn quick_folder(title: &str, path: &str) -> Self {
        let is_trash = title == "Trash" || title == "Recycle Bin";
        Self {
            id: format!("{QUICK_FOLDER_ID}{}", title.to_lowercase()),
            kind: "folder".into(),
            title: title.to_string(),
            context: if is_trash {
                "Pinned \u{b7} Ctrl+D to empty".into()
            } else {
                "Pinned home folder".into()
            },
            kind_label: String::new(),
            path: path.to_string(),
            score: QUICK_FOLDER_SCORE,
            icon: Icon::Resolve {
                glyph: GLYPH_FOLDER,
            },
            open: Open::Path {
                usage: "open_folder",
            },
        }
    }
}

/// Both indexed and level rows prefer a supported own icon. Keep the block's
/// icon behind file icons until the renderer knows whether decoding succeeded.
fn source_icon(row: &Row, own: Option<&str>, block: Option<&str>, home: Option<&str>) -> Icon {
    let fallback = declared_icon(row, block, home);
    match own.map(|icon| declared_icon(row, Some(icon), home)) {
        Some(Icon::File { path, .. }) => Icon::File {
            path,
            fallback: Box::new(fallback),
        },
        Some(icon @ Icon::Text(_)) => icon,
        _ => fallback,
    }
}

/// What a block row draws as: a declared image file, a declared text glyph,
/// the file it names, or the bolt that says Enter performs steps. A macOS
/// symbol name has no counterpart here and falls through.
fn declared_icon(row: &Row, declared: Option<&str>, home: Option<&str>) -> Icon {
    let declared = declared.map(str::trim).filter(|d| !d.is_empty());
    if let Some(declared) = declared {
        let lowered = declared.to_lowercase();
        let tail = strip_home_prefix(declared);
        let is_path =
            looks_like_absolute_path(declared) || tail.is_some() || declared.starts_with('.');
        if is_path && IMAGE_EXTENSIONS.iter().any(|ext| lowered.ends_with(ext)) {
            let expanded = match (tail, home) {
                (Some(rest), Some(home)) => join_path(home, rest),
                _ => declared.to_string(),
            };
            return Icon::File {
                path: PathBuf::from(expanded),
                fallback: Box::new(default_icon(row)),
            };
        }
        let symbol_name = declared
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.');
        if !symbol_name {
            return Icon::Text(declared.to_string());
        }
    }
    default_icon(row)
}

fn default_icon(row: &Row) -> Icon {
    if row.is_its_path() {
        Icon::Resolve { glyph: GLYPH_FILE }
    } else {
        Icon::Glyph(crate::glyphs::ZAP)
    }
}

const MIN_QUICK_FOLDER_PREFIX: usize = 2;

/// Pin the home folders whose name starts with the query above the results.
/// A same-titled app already won the backend's type-priority ranking, so the
/// pin lands right below it instead of displacing it.
pub fn prepend_quick_folders(
    mut rows: Vec<Row>,
    query: &str,
    folders: &[(String, String)],
) -> Vec<Row> {
    let q = query.trim().to_lowercase();
    if q.len() < MIN_QUICK_FOLDER_PREFIX {
        return rows;
    }
    let mut insert_at = 0;
    for (title, path) in folders {
        if !title.to_lowercase().starts_with(&q) || rows.iter().any(|r| r.path == *path) {
            continue;
        }
        let pinned = Row::quick_folder(title, path);
        match rows
            .iter()
            .position(|r| r.kind == "app" && r.title.eq_ignore_ascii_case(title))
        {
            None => {
                rows.insert(insert_at, pinned);
                insert_at += 1;
            }
            Some(rival) => rows.insert(rival + 1, pinned),
        }
    }
    rows
}

/// Stable score-descending merge: a remembered URL rises exactly as far as
/// its frecency earns against local matches, and on ties the local row stays
/// ahead. Mirrors macOS `LauncherView+URLResults.mergeByScore`.
pub fn merge_by_score(local: Vec<Row>, recents: Vec<Row>) -> Vec<Row> {
    if recents.is_empty() {
        return local;
    }
    let mut merged = Vec::with_capacity(local.len() + recents.len());
    let mut local = local.into_iter().peekable();
    let mut recents = recents.into_iter().peekable();
    while let (Some(l), Some(r)) = (local.peek(), recents.peek()) {
        if r.score > l.score {
            merged.extend(recents.next());
        } else {
            merged.extend(local.next());
        }
    }
    merged.extend(local);
    merged.extend(recents);
    merged
}

/// A structural match (scheme, port, path, localhost) cannot be a file or a
/// search, so it ranks top; a bare `host.tld` must never steal the default
/// slot from a real local result, so it sits after the first one.
pub fn place_url_row(url: Row, tier: UrlTier, mut ranked: Vec<Row>) -> Vec<Row> {
    let at = match tier {
        UrlTier::Structural => 0,
        _ => ranked.len().min(1),
    };
    ranked.insert(at, url);
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_info_keeps_the_last_three_parents() {
        let home = Some("C:\\Users\\ayush");
        let info = |path: &str| path_info_in(path, home);
        assert_eq!(info("C:\\Users\\ayush\\Downloads\\a.pdf"), "Downloads");
        assert_eq!(info("c:/users/ayush/Desktop/x/y/z/a.txt"), "…\\x\\y\\z");
        assert_eq!(info("C:\\Users\\ayush\\a.txt"), "ayush");
        assert_eq!(
            info("C:\\Program Files\\Git\\git.exe"),
            "C:\\Program Files\\Git"
        );
        assert_eq!(info("C:\\a.txt"), "C:\\");
        assert_eq!(
            info("D:\\one\\two\\three\\four\\f.txt"),
            "…\\two\\three\\four"
        );
        assert_eq!(
            path_info_in("/home/k/src/look/main.go", None),
            "…\\k\\src\\look"
        );
        assert_eq!(path_info_in("/a.txt", None), "\\");
    }

    fn row(title: &str, kind: &str, score: i64) -> Row {
        Row::from_engine(SearchResult {
            id: format!("{kind}:{title}"),
            kind: kind.into(),
            title: title.into(),
            subtitle: None,
            path: format!("/x/{title}"),
            score,
            icon: None,
            last_used_at_unix_s: None,
        })
    }

    #[test]
    fn a_source_row_wears_its_own_icon_over_its_blocks() {
        let mut r = row("GitHub", "app", 0);
        r.dress_source(
            Some("Browser history"),
            Some("/tmp/fav/github.com.png"),
            Some("🌐"),
            None,
        );
        assert!(
            matches!(&r.icon, Icon::File { path, fallback } if path.ends_with("github.com.png") && matches!(fallback.as_ref(), Icon::Text(t) if t == "🌐"))
        );

        let mut plain = row("Other", "app", 0);
        plain.dress_source(Some("Browser history"), None, Some("🌐"), None);
        assert!(matches!(&plain.icon, Icon::Text(t) if t == "🌐"));

        // An own icon that draws as nothing does not hide the block's.
        let mut bare = row("Bare", "app", 0);
        bare.dress_source(Some("Browser history"), Some("globe"), Some("🌐"), None);
        assert!(matches!(&bare.icon, Icon::Text(t) if t == "🌐"));
    }

    #[test]
    fn indexed_and_level_rows_share_icon_precedence() {
        for own in [
            None,
            Some(""),
            Some("  "),
            Some("globe"),
            Some("hammer.fill"),
            Some("🚀"),
            Some("~/fav/site.png"),
        ] {
            let mut indexed = row("Site", "action", 0);
            indexed.dress_source(Some("Sites"), own, Some("🌐"), Some("/home/test"));
            let level = Row::level_row(
                linows_backend::look_engine::sources::LevelRow {
                    candidate_id: "source:test:site".into(),
                    id: "site".into(),
                    title: "Site".into(),
                    subtitle: String::new(),
                    path: None,
                    icon: own.map(str::to_string),
                },
                0,
                1,
                Some("Sites"),
                Some("🌐"),
                Some("/home/test"),
            );
            for icon in [&indexed.icon, &level.icon] {
                match own {
                    Some("🚀") => assert!(matches!(icon, Icon::Text(t) if t == "🚀")),
                    Some("~/fav/site.png") => assert!(matches!(icon,
                        Icon::File { path, fallback }
                            if path == &PathBuf::from("/home/test/fav/site.png")
                            && matches!(fallback.as_ref(), Icon::Text(t) if t == "🌐")
                    )),
                    _ => assert!(matches!(icon, Icon::Text(t) if t == "🌐")),
                }
            }
        }
    }

    #[test]
    fn file_icons_keep_the_block_image_and_default_as_fallbacks() {
        let mut r = row("Site", "action", 0);
        r.path.clear();
        r.dress_source(
            None,
            Some("/missing/site.png"),
            Some("/missing/block.png"),
            None,
        );
        let Icon::File { path, fallback } = &r.icon else {
            panic!("own image lost")
        };
        assert_eq!(path, &PathBuf::from("/missing/site.png"));
        let Icon::File { path, fallback } = fallback.as_ref() else {
            panic!("block image lost")
        };
        assert_eq!(path, &PathBuf::from("/missing/block.png"));
        assert!(matches!(fallback.as_ref(), Icon::Glyph(g) if *g == crate::glyphs::ZAP));
    }

    #[test]
    fn a_windows_image_path_is_a_file_icon_not_text() {
        let r = row("Win", "app", 0);
        for path in [
            r"C:\icons\a.png",
            "D:/icons/a.png",
            r"\\srv\share\a.ico",
            r"~\icons\a.png",
        ] {
            assert!(
                matches!(declared_icon(&r, Some(path), None), Icon::File { .. }),
                "{path}"
            );
        }
        // A home-relative one expands against home, either separator.
        assert!(matches!(
            declared_icon(&r, Some(r"~\icons\a.png"), Some("/home/k")),
            Icon::File { path, .. } if path.starts_with("/home/k")
        ));
        // Not an image: still text, as before.
        assert!(matches!(
            declared_icon(&r, Some(r"C:\icons\a.txt"), None),
            Icon::Text(_)
        ));
    }

    #[test]
    fn files_and_folders_are_on_disk_by_kind() {
        assert!(row("gone.txt", "file", 0).on_disk());
        assert!(row("gone", "folder", 0).on_disk());
        assert!(!row("Files", "app", 0).on_disk());
    }

    #[test]
    fn a_declared_row_is_on_disk_once_its_path_is() {
        let dir = std::env::temp_dir().join(format!("look-on-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("image.jpg");
        std::fs::write(&file, b"").unwrap();

        let declared = |title: &str, path: &str| {
            let mut out = row(title, KIND_ACTION, 0);
            out.path = path.into();
            out
        };
        assert!(declared("image.jpg", &file.to_string_lossy()).on_disk());
        assert!(declared("main", &dir.to_string_lossy()).on_disk());
        assert!(!declared("gone.jpg", &format!("{}.gone", file.display())).on_disk());
        assert!(!declared("Deploy", "").on_disk());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pinned_folder_sits_below_its_app_namesake() {
        let rows = vec![row("Documents", "app", 10), row("notes", "file", 5)];
        let folders = vec![("Documents".to_string(), "/home/k/Documents".to_string())];
        let out = prepend_quick_folders(rows, "doc", &folders);
        assert_eq!(out[0].kind, "app");
        assert!(out[1].id.starts_with("quickfolder:"));
    }

    #[test]
    fn merge_keeps_local_ahead_on_ties() {
        let out = merge_by_score(vec![row("a", "file", 5)], vec![Row::url("x.com", "", 5)]);
        assert_eq!(out[0].title, "a");
    }

    #[test]
    fn open_verbs_match_each_row_action() {
        assert_eq!(Open::Path { usage: "open_app" }.verb(), "Open");
        assert_eq!(Open::Url("https://example.com".into()).verb(), "Open");
        assert_eq!(Open::Calc { raw: "4".into() }.verb(), "Copy");
        assert_eq!(Open::Prefix("f\"".into()).verb(), "Pick");
        assert_eq!(Open::Command("calc".into()).verb(), "Run");
    }
}
