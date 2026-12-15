//! Start Talaria on Windows login without opening the launcher.

use std::path::Path;

use crate::platform::windows::autostart as os;

/// Passed by the login entry: start in the background, no window until the
/// hotkey asks for one.
pub const HIDDEN_ARG: &str = "--hidden";

/// Debug builds never register: the entry would point at `target/debug` and
/// the next login would start the dev build. Turning it off still goes
/// through.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    if enabled && cfg!(debug_assertions) {
        return Ok(());
    }
    os::set(enabled)
}

pub fn get_autostart() -> bool {
    os::get()
}

/// Drops a login entry that starts a binary from this one's directory. Dev
/// builds call it at startup: one that registered itself before the guard in
/// `set_autostart` would otherwise come back at every login.
pub fn unregister_own_dir() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let own = exe.parent().is_some_and(|dir| {
        os::registered_command().is_some_and(|command| command_in_dir(&command, dir))
    });
    if own {
        let _ = os::set(false);
    }
}

/// `command` is the entry as registered: the binary, quoted when its path
/// needs it, then arguments. Windows paths compare without case.
fn command_in_dir(command: &str, dir: &Path) -> bool {
    let command = command.trim_start_matches('"');
    Path::new(&command.to_lowercase()).starts_with(dir.to_string_lossy().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::command_in_dir;
    use std::path::Path;

    const DIR: &str = "/home/u/my look/target/debug";

    #[test]
    fn matches_binaries_in_the_dir() {
        let dir = Path::new(DIR);
        assert!(command_in_dir(&format!("{DIR}/talaria"), dir));
        assert!(command_in_dir(
            &format!("\"{DIR}/talaria-tauri\" --hidden"),
            dir
        ));
    }

    #[test]
    fn ignores_other_dirs() {
        let dir = Path::new(DIR);
        assert!(!command_in_dir("/usr/bin/talaria --hidden", dir));
        assert!(!command_in_dir(&format!("{DIR}-old/talaria"), dir));
    }
}
