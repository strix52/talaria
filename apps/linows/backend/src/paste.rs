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
        wait_for_focus_to_leave();
        std::thread::sleep(SETTLE);
        if !crate::platform::windows::keysynth::send_paste() {
            eprintln!("[paste] the chord reached nothing; the items are still on the clipboard");
        }
    });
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

/// Every Windows app takes plain Ctrl+V, terminals included, so there is no
/// target to name: only wait for the keyboard to leave the launcher.
fn wait_for_focus_to_leave() {
    let deadline = Instant::now() + FOCUS_TIMEOUT;
    while Instant::now() < deadline && crate::platform::windows::keysynth::self_is_foreground() {
        std::thread::sleep(FOCUS_POLL);
    }
}
