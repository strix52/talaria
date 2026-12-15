//! Collect Windows system information for the launcher.

use serde::Serialize;

#[derive(Serialize)]
pub struct SysInfoEntry {
    pub label: String,
    pub value: String,
}
pub fn get_system_info() -> Vec<Vec<SysInfoEntry>> {
    crate::platform::windows::sysinfo::collect()
}
