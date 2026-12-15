pub(crate) mod paths;

mod windows;

use windows as platform_impl;

pub(crate) struct SettingsCatalogEntry {
    pub(crate) title: &'static str,
    pub(crate) target: &'static str,
    pub(crate) candidate_id_suffix: &'static str,
    pub(crate) aliases: &'static str,
}

pub(crate) fn app_scan_roots() -> &'static [&'static str] {
    platform_impl::APP_SCAN_ROOTS
}

pub(crate) fn discover_windows_installed_apps(
    config: &crate::config::RuntimeConfig,
    tx: std::sync::mpsc::SyncSender<look_indexing::Candidate>,
) {
    windows::discover_installed_apps(config, tx)
}

pub(crate) use windows::control_panel::ControlPanelEntry as WindowsControlPanelEntry;

pub(crate) fn windows_control_panel_catalog() -> &'static [WindowsControlPanelEntry] {
    windows::CONTROL_PANEL_CATALOG
}

pub(crate) fn windows_control_panel_target_path(entry: &WindowsControlPanelEntry) -> String {
    windows::control_panel_target_path(entry)
}

pub(crate) fn file_scan_root_suffixes() -> &'static [&'static str] {
    platform_impl::FILE_SCAN_ROOT_SUFFIXES
}

pub(crate) fn risky_scan_roots() -> &'static [&'static str] {
    platform_impl::RISKY_SCAN_ROOTS
}

pub(crate) fn settings_url_scheme_prefix() -> &'static str {
    platform_impl::SETTINGS_URL_SCHEME_PREFIX
}

pub(crate) fn settings_subtitle_prefix() -> &'static str {
    platform_impl::SETTINGS_SUBTITLE_PREFIX
}

pub(crate) fn settings_catalog() -> &'static [SettingsCatalogEntry] {
    platform_impl::SETTINGS_CATALOG
}

#[cfg(test)]
pub(crate) fn all_settings_catalogs() -> Vec<&'static [SettingsCatalogEntry]> {
    vec![platform_impl::SETTINGS_CATALOG]
}

pub(crate) fn settings_entry_available(_entry: &SettingsCatalogEntry) -> bool {
    true
}

/// Windows always has a Settings app.
pub(crate) fn has_settings_app() -> bool {
    true
}
