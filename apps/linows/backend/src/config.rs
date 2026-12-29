use serde::{Deserialize, Serialize};

static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Serialize)]
pub struct ConfigPayload {
    pub path: String,
    pub entries: Vec<ConfigEntry>,
}

#[derive(Serialize)]
pub struct ConfigEntry {
    pub key: String,
    pub value: String,
}

#[derive(Deserialize)]
pub struct ConfigUpdate {
    pub key: String,
    pub value: String,
}
pub fn get_config() -> ConfigPayload {
    let path = config_file_path();
    let path_str = path.to_string_lossy().to_string();
    let contents = std::fs::read_to_string(&path).unwrap_or_default();
    ConfigPayload {
        path: path_str,
        entries: parse_config_entries(&contents),
    }
}

/// Parses config lines keeping only the last effective assignment per key,
/// matching the parser's last-value-wins semantics.
fn parse_config_entries(contents: &str) -> Vec<ConfigEntry> {
    let mut entries: Vec<ConfigEntry> = Vec::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_string();
            let value = value.trim().to_string();
            entries.retain(|existing| existing.key != key);
            entries.push(ConfigEntry { key, value });
        }
    }
    entries
}
pub fn set_config(updates: Vec<ConfigUpdate>) -> Result<(), String> {
    write_config(updates, &[])
}

/// `updates` replace or append their lines, `removals` take theirs out.
/// One writer at a time: this is a read-modify-write of the whole file,
/// and two threads crossing would drop each other's keys.
pub fn write_config(updates: Vec<ConfigUpdate>, removals: &[String]) -> Result<(), String> {
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = config_file_path();
    write_config_to(&path, &updates, removals)?;
    invalidate_cache();
    Ok(())
}

fn write_config_to(
    path: &std::path::Path,
    updates: &[ConfigUpdate],
    removals: &[String],
) -> Result<(), String> {
    // Distinguish "file absent" (fine, start from empty) from "file exists but
    // is unreadable" (bad permissions, non-UTF-8). Treating an unreadable file
    // as empty and writing back only this call's keys would erase every other
    // setting, comment, and blank line - a single slider save wiping the file.
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Refusing to overwrite an unreadable config: {e}")),
    };
    let output = apply_config_edits(&contents, updates, removals);
    look_engine::config::replace_file(path, &output)
        .map_err(|e| format!("Failed to write config: {e}"))
}

fn apply_config_edits(contents: &str, updates: &[ConfigUpdate], removals: &[String]) -> String {
    let mut lines: Vec<String> = contents
        .lines()
        .filter(|line| !removals.iter().any(|key| assigns(line, key)))
        .map(|l| l.to_string())
        .collect();

    for update in updates {
        let new_line = format!("{}={}", update.key, update.value);
        if let Some(last) = lines.iter().rposition(|line| assigns(line, &update.key)) {
            lines[last] = new_line;
            let mut index = 0;
            lines.retain(|line| {
                let keep = index == last || !assigns(line, &update.key);
                index += 1;
                keep
            });
        } else {
            lines.push(new_line);
        }
    }

    let mut output = lines.join("\n");
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}
/// An uncommented `key=...` line for `key`.
fn assigns(line: &str, key: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.starts_with('#')
        && trimmed
            .split_once('=')
            .is_some_and(|(k, _)| k.trim() == key)
}

pub fn reset_config() -> Result<(), String> {
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = config_file_path();
    reset_config_to(&path)?;
    invalidate_cache();
    Ok(())
}

fn reset_config_to(path: &std::path::Path) -> Result<(), String> {
    look_engine::config::replace_file(path, &default_config_contents())
        .map_err(|e| format!("Failed to reset config: {e}"))
}

/// Reset's template: the engine's, then keys only this shell reads.
fn default_config_contents() -> String {
    look_engine::config::default_config_contents() + SHELL_CONFIG_SECTION
}

const SHELL_CONFIG_SECTION: &str = "\n\
# Right end of the search bar: pinned, script, none\n\
bar_slot=none\n\
# With bar_slot=pinned: up to nine app ids, filled by Pin to bar on an app row\n\
pinned_apps=\n\
# With bar_slot=script: a command, or the path of a script, whose first\n\
# output line the bar shows\n\
bar_script=\n\
\n\
# Home-screen inner gap in px (0-24). 0 keeps the classic framed panel;\n\
# above 0 the home screen splits into floating tiles separated by this\n\
# gap. Unset takes the built-in default.\n\
# inner_gap=\n\
\n\
\n\
# Launcher animations - the arrival, the entrance staggers, the selection\n\
# glide. false shows every change instantly.\n\
animations_enabled=true\n\
\n\
# Clipboard history (:clip). true keeps copied text and images on this PC,\n\
# unencrypted, for 30 days. Clips that an app marks private are never kept.\n\
clipboard_history_enabled=false\n\
\n\
# UI theme: unset takes the built-in default. Pick one in Settings.\n\
# ui_theme=\n";

/// Re-exported, not repeated: a second name is a second file.
pub use look_engine::config_path::ENV_CONFIG_PATH;

const QUERY_RETENTION_SECONDS_KEY: &str = "query_retention_seconds";
pub const QUERY_RETENTION_SECONDS_DEFAULT: i64 = 5;
/// The opt-out every negative value normalizes to.
pub const QUERY_RETENTION_SECONDS_NEVER: i64 = -1;
/// Drops a trailing comment. `#` only starts one at the beginning of the line or after
/// whitespace, so it survives inside a value: cutting at the first `#` anywhere would
/// truncate a path like `/Users/me/pic#1.png` down to `/Users/me/pic`, silently
/// corrupting the setting. Must stay in step with the cross-platform reader
/// in `core/engine/src/config.rs` (`strip_comments`), since both parse the same file.
pub fn strip_inline_comment(value: &str) -> &str {
    let mut previous_is_whitespace = true;
    for (index, character) in value.char_indices() {
        if character == '#' && previous_is_whitespace {
            return &value[..index];
        }
        previous_is_whitespace = character.is_whitespace();
    }
    value
}

/// The keys every window show reads. Read once and kept until the user
/// reloads or Talaria writes the file. Showing the launcher never
/// touches the disk.
struct ShowValues {
    retention_secs: i64,
}

static SHOW_VALUES: std::sync::Mutex<Option<ShowValues>> = std::sync::Mutex::new(None);

fn show_values<T>(pick: impl FnOnce(&ShowValues) -> T) -> T {
    let mut slot = SHOW_VALUES.lock().unwrap_or_else(|p| p.into_inner());
    let values = slot.get_or_insert_with(|| {
        let contents = std::fs::read_to_string(config_file_path()).unwrap_or_default();
        ShowValues {
            retention_secs: parse_query_retention_seconds(&contents),
        }
    });
    pick(values)
}

/// Drops what the shows keep, so the next one reads the file: on a reload,
/// and after Talaria's own writes.
pub fn invalidate_cache() {
    *SHOW_VALUES.lock().unwrap_or_else(|p| p.into_inner()) = None;
    crate::clipboard_history::apply_config();
}

/// A true/false key as the file has it now, or `None` when it is not set.
pub fn flag(key: &str) -> Option<bool> {
    let contents = std::fs::read_to_string(config_file_path()).unwrap_or_default();
    last_value(&contents, key).map(|value| value.eq_ignore_ascii_case("true"))
}

/// The value of the last uncommented `key=value` line for `key`, trimmed.
fn last_value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    let mut last: Option<&str> = None;
    for raw_line in contents.lines() {
        let line = strip_inline_comment(raw_line).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            last = Some(value.trim());
        }
    }
    last
}

/// How long the main query survives while the launcher is hidden. A negative
/// value keeps it indefinitely.
pub fn query_retention_seconds() -> i64 {
    show_values(|v| v.retention_secs)
}

/// Parses `query_retention_seconds` out of raw config contents. The last
/// assignment wins; returns the default only when the key is absent or
/// unparseable, so any number the user writes is the number they get.
fn parse_query_retention_seconds(contents: &str) -> i64 {
    let Some(value) = last_value(contents, QUERY_RETENTION_SECONDS_KEY) else {
        return QUERY_RETENTION_SECONDS_DEFAULT;
    };
    match value.parse::<i64>() {
        Ok(parsed) if parsed < 0 => QUERY_RETENTION_SECONDS_NEVER,
        Ok(parsed) => parsed,
        Err(_) => QUERY_RETENTION_SECONDS_DEFAULT,
    }
}

/// The config file to read and write, migrating a legacy `~/.talaria.config` into
/// `~/.talaria/` the first time.
///
/// Delegates to the shared resolver, home directory included: the app writes
/// this file as well as reading it, so a second answer would read one file and
/// save to another.
pub fn config_file_path() -> std::path::PathBuf {
    look_engine::config_path::current()
        .unwrap_or_else(|| look_engine::config_path::resolve_home(std::path::Path::new(".")))
        .path
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parsing rules, without the filesystem or the shared
    /// `TALARIA_CONFIG_PATH` env var behind them.
    #[test]
    fn query_retention_defaults_to_clearing_not_to_never() {
        assert_ne!(
            QUERY_RETENTION_SECONDS_DEFAULT,
            QUERY_RETENTION_SECONDS_NEVER
        );
        const { assert!(QUERY_RETENTION_SECONDS_DEFAULT > 0) };
    }

    #[test]
    fn query_retention_missing_key_falls_back_to_default() {
        assert_eq!(
            parse_query_retention_seconds(""),
            QUERY_RETENTION_SECONDS_DEFAULT
        );
        assert_eq!(
            parse_query_retention_seconds("file_scan_limit=8000\nui_animations=true\n"),
            QUERY_RETENTION_SECONDS_DEFAULT
        );
    }

    #[test]
    fn query_retention_honors_every_value_the_user_writes() {
        assert_eq!(
            parse_query_retention_seconds("query_retention_seconds=0\n"),
            0
        );
        assert_eq!(
            parse_query_retention_seconds("query_retention_seconds=3\n"),
            3
        );
        assert_eq!(
            parse_query_retention_seconds("query_retention_seconds=12\n"),
            12
        );
    }

    #[test]
    fn query_retention_normalizes_every_negative_to_never() {
        for raw in [
            "query_retention_seconds=-1\n",
            "query_retention_seconds=-2\n",
            "query_retention_seconds=-900\n",
        ] {
            assert_eq!(
                parse_query_retention_seconds(raw),
                QUERY_RETENTION_SECONDS_NEVER,
                "raw={raw:?}"
            );
        }
    }

    #[test]
    fn query_retention_rejects_unparseable_values() {
        for raw in [
            "query_retention_seconds=abc\n",
            "query_retention_seconds=1.5\n",
            "query_retention_seconds=\n",
        ] {
            assert_eq!(
                parse_query_retention_seconds(raw),
                QUERY_RETENTION_SECONDS_DEFAULT,
                "raw={raw:?}"
            );
        }
    }

    #[test]
    fn query_retention_ignores_whitespace_and_comments() {
        assert_eq!(
            parse_query_retention_seconds("  query_retention_seconds = 7   # tested value\n"),
            7
        );
        assert_eq!(
            parse_query_retention_seconds("# query_retention_seconds=9\n"),
            QUERY_RETENTION_SECONDS_DEFAULT
        );
    }

    #[test]
    fn query_retention_key_must_match_exactly() {
        assert_eq!(
            parse_query_retention_seconds("my_query_retention_seconds=9\n"),
            QUERY_RETENTION_SECONDS_DEFAULT
        );
    }

    #[test]
    fn query_retention_last_assignment_wins() {
        assert_eq!(
            parse_query_retention_seconds(
                "query_retention_seconds=-1\n\
                 query_retention_seconds=8\n"
            ),
            8
        );
        assert_eq!(
            parse_query_retention_seconds(
                "query_retention_seconds=8\n\
                 query_retention_seconds=3\n"
            ),
            3
        );
    }

    #[test]
    fn reset_template_starts_from_the_engine_template() {
        assert!(
            default_config_contents().starts_with(&look_engine::config::default_config_contents())
        );
    }

    #[test]
    fn reset_template_hides_the_bar_slot() {
        assert!(default_config_contents().contains(
            "
bar_slot=none
"
        ));
    }

    #[test]
    fn parse_config_entries_keeps_last_effective_value_per_key() {
        let entries = parse_config_entries(
            "# comment\n\
             ui_theme=dracula\n\
             bar_slot=pinned\n\
             ui_theme=\n\
             app_exclude_names=Foo\n\
             app_exclude_names=Bar\n",
        );
        let pairs: Vec<(&str, &str)> = entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("bar_slot", "pinned"),
                ("ui_theme", ""),
                ("app_exclude_names", "Bar"),
            ]
        );
    }

    #[test]
    fn apply_config_edits_replaces_last_effective_line_and_drops_earlier_duplicates() {
        let edited = apply_config_edits(
            "ui_theme=dracula\n# keep comment\nbar_slot=none\nui_theme=nord\n",
            &[ConfigUpdate {
                key: "ui_theme".into(),
                value: "solarized".into(),
            }],
            &["bar_slot".into()],
        );
        assert_eq!(edited, "# keep comment\nui_theme=solarized\n");
    }

    #[test]
    fn write_and_reset_config_to_are_atomic_and_update_last_effective_value() {
        let dir = std::env::temp_dir().join(format!(
            "talaria-config-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "ui_theme=old\nbar_slot=pinned\nui_theme=newer\n").unwrap();

        write_config_to(
            &path,
            &[ConfigUpdate {
                key: "ui_theme".into(),
                value: "fresh".into(),
            }],
            &[],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "bar_slot=pinned\nui_theme=fresh\n"
        );

        reset_config_to(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            default_config_contents()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
