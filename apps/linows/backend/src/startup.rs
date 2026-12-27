//! What every shell does before it opens a window.

use std::path::{Path, PathBuf};

use crate::{autostart, cli_path, config};

mod look_import;

pub fn import_look_data() -> std::io::Result<()> {
    if uses_production_data() {
        look_import::migrate()?;
    }
    Ok(())
}

fn uses_production_data() -> bool {
    is_production_data(
        cfg!(debug_assertions),
        std::env::var_os("LOOK_PACE_PROBE").is_some(),
        look_sources::overridden_data_dir().is_some(),
        has_override(config::ENV_CONFIG_PATH),
        has_override(crate::state::ENV_DB_PATH),
    )
}

fn is_production_data(
    debug: bool,
    pace_probe: bool,
    has_data_dir: bool,
    has_config_path: bool,
    has_db_path: bool,
) -> bool {
    !debug && !pace_probe && !has_data_dir && !has_config_path && !has_db_path
}

pub fn data_dir() -> PathBuf {
    let home = look_engine::config_path::home().unwrap_or_else(|| ".".to_string());
    crate::look_sources::data_dir(Path::new(&home))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct IsolationPlan {
    data_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    db_path: Option<PathBuf>,
}

fn isolated_data_plan(
    production: &Path,
    debug: bool,
    pace_probe: bool,
    has_data_dir: bool,
    has_config_path: bool,
    has_db_path: bool,
) -> IsolationPlan {
    if has_data_dir {
        return IsolationPlan::default();
    }
    if pace_probe {
        return IsolationPlan {
            data_dir: Some(production.join("measurement")),
            ..IsolationPlan::default()
        };
    }
    if debug {
        // Keep the previous debug config and DB when they exist. Their paths
        // never belonged to the release app, even though the directory did.
        let legacy_config = production.join("config.dev");
        let legacy_db = production.join("talaria.dev.db");
        return IsolationPlan {
            data_dir: Some(production.join("dev")),
            config_path: (!has_config_path && legacy_config.is_file()).then_some(legacy_config),
            db_path: (!has_db_path && legacy_db.is_file()).then_some(legacy_db),
        };
    }
    IsolationPlan::default()
}

/// Isolate probes and debug builds. Call before starting any threads.
pub fn setup_isolated_data() {
    let home = look_engine::config_path::home().unwrap_or_else(|| ".".to_string());
    let production = look_sources::default_data_dir(Path::new(&home));
    let plan = isolated_data_plan(
        &production,
        cfg!(debug_assertions),
        std::env::var_os("LOOK_PACE_PROBE").is_some(),
        look_sources::overridden_data_dir().is_some(),
        has_override(config::ENV_CONFIG_PATH),
        has_override(crate::state::ENV_DB_PATH),
    );
    if let Some(config_path) = plan.config_path {
        // SAFETY: Called before application threads start.
        unsafe { std::env::set_var(config::ENV_CONFIG_PATH, config_path) };
    }
    if let Some(db_path) = plan.db_path {
        // SAFETY: Called before application threads start.
        unsafe { std::env::set_var(crate::state::ENV_DB_PATH, db_path) };
    }
    if let Some(root) = plan.data_dir {
        // SAFETY: Called before application threads start.
        unsafe { std::env::set_var(look_sources::DATA_DIR_ENV, root) };
    }
}

fn has_override(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

/// Sync OS integrations (autostart, PATH) with config on every launch, so the
/// registered exe path stays valid after updates or reinstalls.
///
/// Debug and isolated instances leave the installed app's registration alone.
pub fn sync_integrations() {
    if !uses_production_data() {
        return;
    }

    let content = std::fs::read_to_string(config::config_file_path()).unwrap_or_default();

    const KEY: &str = "launch_at_login";
    let enabled = config_flag(&content, KEY).unwrap_or_else(|| {
        // First launch: enable by default and persist.
        let _ = config::set_config(vec![config::ConfigUpdate {
            key: KEY.into(),
            value: "true".into(),
        }]);
        true
    });
    let _ = autostart::set_autostart(enabled);

    // No default for PATH: an absent key leaves it alone, since the install
    // script may have added the entry already. Off the main thread because the
    // environment broadcast can block for up to a second.
    if let Some(enabled) = config_flag(&content, "add_to_path") {
        std::thread::spawn(move || {
            let _ = cli_path::set_cli_path(enabled);
        });
    }
}

/// Reads a `key=true|false` line straight off the config text. Cheaper than a
/// full parse, and runs before the window opens.
fn config_flag(content: &str, key: &str) -> Option<bool> {
    content.lines().rev().find_map(|raw_line| {
        let line = config::strip_inline_comment(raw_line).trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        line.split_once('=')
            .filter(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim() == "true")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_data_check_rejects_any_isolated_mode() {
        assert!(is_production_data(false, false, false, false, false));
        assert!(!is_production_data(true, false, false, false, false));
        assert!(!is_production_data(false, true, false, false, false));
        assert!(!is_production_data(false, false, true, false, false));
        assert!(!is_production_data(false, false, false, true, false));
        assert!(!is_production_data(false, false, false, false, true));
    }

    #[test]
    fn isolated_data_plan_respects_explicit_data_dir_then_probe_then_debug() {
        let production = std::env::temp_dir().join(format!(
            "talaria-startup-plan-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&production);
        std::fs::create_dir_all(&production).unwrap();
        let legacy_config = production.join("config.dev");
        let legacy_db = production.join("talaria.dev.db");
        std::fs::write(&legacy_config, "").unwrap();
        std::fs::write(&legacy_db, "").unwrap();

        // Explicit TALARIA_DATA_DIR wins over both probe and debug.
        assert_eq!(
            isolated_data_plan(&production, true, true, true, false, false),
            IsolationPlan::default()
        );
        // Probe wins over debug and does not adopt legacy dev files.
        assert_eq!(
            isolated_data_plan(&production, true, true, false, false, false),
            IsolationPlan {
                data_dir: Some(production.join("measurement")),
                config_path: None,
                db_path: None,
            }
        );
        // Debug isolates into `dev` while keeping existing legacy dev files
        // unless individually overridden.
        assert_eq!(
            isolated_data_plan(&production, true, false, false, false, false),
            IsolationPlan {
                data_dir: Some(production.join("dev")),
                config_path: Some(legacy_config),
                db_path: Some(legacy_db),
            }
        );
        assert_eq!(
            isolated_data_plan(&production, true, false, false, true, true),
            IsolationPlan {
                data_dir: Some(production.join("dev")),
                config_path: None,
                db_path: None,
            }
        );
        // Release without overrides touches nothing.
        assert_eq!(
            isolated_data_plan(&production, false, false, false, false, false),
            IsolationPlan::default()
        );

        let _ = std::fs::remove_dir_all(&production);
    }

    #[test]
    fn config_flag_uses_last_assignment_and_ignores_inline_comments() {
        assert_eq!(
            config_flag(
                "launch_at_login=false\nlaunch_at_login=true  # default\n",
                "launch_at_login"
            ),
            Some(true)
        );
        assert_eq!(
            config_flag("# launch_at_login=true\n", "launch_at_login"),
            None
        );
    }
}
