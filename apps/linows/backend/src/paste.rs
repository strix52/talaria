//! Ctrl+I pastes chosen files or folders into the previous app.
//!
//! The frontend has copied the row already, so what is left is the part a web
//! view cannot do: get out of the way, then type the paste chord into the
//! window underneath once it has the keyboard back.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::host::LauncherWindow;

const HIDE_POLL: Duration = Duration::from_millis(10);
const HIDE_TIMEOUT: Duration = Duration::from_millis(600);
const FOCUS_POLL: Duration = Duration::from_millis(15);
const FOCUS_TIMEOUT: Duration = Duration::from_millis(400);
/// A window that has just taken focus still has to give some text view the
/// cursor. Also the whole wait where the session will not name the focus.
const SETTLE: Duration = Duration::from_millis(80);

/// Why the chord cannot be sent, asked while the launcher is still up to show
/// the answer. `None` means go ahead.
pub fn clipboard_paste_blocker() -> Option<String> {
    None
}
pub fn paste_into_focused_app(window: Arc<dyn LauncherWindow>) {
    window.hide();
    std::thread::spawn(move || {
        // Sent any earlier, the chord types into the launcher on its way out.
        if !wait_until_hidden(window.as_ref()) {
            return;
        }
        let shift = wait_for_target().is_some_and(|app| is_terminal(&app));
        std::thread::sleep(SETTLE);
        if !send_paste(shift) {
            eprintln!("[paste] the chord reached nothing; the items are still on the clipboard");
        }
    });
}

fn send_paste(shift: bool) -> bool {
    crate::platform::windows::keysynth::send_paste(shift)
}

fn wait_until_hidden(window: &dyn LauncherWindow) -> bool {
    let deadline = Instant::now() + HIDE_TIMEOUT;
    while Instant::now() < deadline {
        if !window.is_visible() {
            return true;
        }
        std::thread::sleep(HIDE_POLL);
    }
    false
}

/// Nothing to name: every Windows app takes plain Ctrl+V, terminals included.
fn wait_for_target() -> Option<String> {
    let deadline = Instant::now() + FOCUS_TIMEOUT;
    while Instant::now() < deadline && crate::platform::windows::keysynth::self_is_foreground() {
        std::thread::sleep(FOCUS_POLL);
    }
    None
}

/// Ctrl+V in a terminal is the literal-next key; paste there is Ctrl+Shift+V.
fn is_terminal(app_id: &str) -> bool {
    let id = app_id.trim();
    if id.is_empty() {
        return false;
    }
    if look_tools::surface(id) == look_tools::Surface::Terminal {
        return true;
    }
    // A reverse-DNS app id names the binary in its last segment.
    id.rsplit('.')
        .next()
        .is_some_and(|stem| look_tools::surface(stem) == look_tools::Surface::Terminal)
}

#[cfg(test)]
mod tests {
    use super::is_terminal;

    #[test]
    fn terminals_are_recognised_by_app_id() {
        assert!(is_terminal("kitty"));
        assert!(is_terminal("Alacritty"));
        // Legacy names exercise the terminal catalog and reverse-DNS parser,
        // not support for another platform’s clipboard.
        assert!(is_terminal("foot"));
        assert!(is_terminal("org.kde.konsole"));
        assert!(is_terminal("org.gnome.Terminal"));
        assert!(is_terminal("org.gnome.Console"));
        assert!(is_terminal("com.mitchellh.ghostty"));
    }

    #[test]
    fn ordinary_apps_are_not_terminals() {
        assert!(!is_terminal("firefox"));
        assert!(!is_terminal("org.gnome.Nautilus"));
        assert!(!is_terminal(""));
    }
}
