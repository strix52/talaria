//! Add the Talaria executable directory to the Windows user PATH.

/// Debug builds never add themselves: the entry would be `target\debug`.
/// Removing still goes through.
pub fn set_cli_path(enabled: bool) -> Result<(), String> {
    if enabled && cfg!(debug_assertions) {
        return Ok(());
    }
    crate::platform::windows::path_env::set(enabled)
}
pub fn get_cli_path() -> bool {
    crate::platform::windows::path_env::get()
}
