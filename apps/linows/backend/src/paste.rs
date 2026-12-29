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
const RELEASE_POLL: Duration = Duration::from_millis(15);
const RELEASE_TIMEOUT: Duration = Duration::from_millis(1500);
/// Between two pastes. The app reads the clipboard some time after the chord,
/// so replacing the content sooner would paste the second item twice.
const BETWEEN: Duration = Duration::from_millis(450);

/// Why the chord cannot be sent, asked while the launcher is still up to show
/// the answer. `None` means go ahead.
pub fn clipboard_paste_blocker() -> Option<String> {
    None
}
pub fn paste_into_focused_app(window: Arc<dyn LauncherWindow>) {
    paste_in_turn(window, 1, |_| Ok(()));
}

/// Pastes `count` times into the app underneath. The first item is on the
/// clipboard already; `place` puts each later one there. Stops when the user
/// moves to another window, rather than pasting into it.
pub fn paste_in_turn(
    window: Arc<dyn LauncherWindow>,
    count: usize,
    place: impl Fn(usize) -> Result<(), String> + Send + 'static,
) {
    use crate::platform::windows::keysynth;

    window.hide();
    std::thread::spawn(move || {
        // Sent any earlier, the chord types into the launcher on its way out.
        if !wait_until_hidden(window.as_ref()) {
            return;
        }
        wait_for_focus_to_leave();
        std::thread::sleep(SETTLE);
        let target = keysynth::foreground_window();
        for index in 0..count {
            if index > 0 {
                std::thread::sleep(BETWEEN);
                if let Err(e) = place(index) {
                    eprintln!("[paste] stopped after {index} of {count}: {e}");
                    return;
                }
            }
            wait_for_release();
            if index > 0 && keysynth::foreground_window() != target {
                eprintln!("[paste] stopped after {index} of {count}: another window took over");
                return;
            }
            if !keysynth::send_paste() {
                eprintln!(
                    "[paste] the chord reached nothing; the items are still on the clipboard"
                );
                return;
            }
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

/// Ctrl+Shift+V is a different command in many apps, so give the fingers a
/// moment to come off Shift.
fn wait_for_release() {
    let deadline = Instant::now() + RELEASE_TIMEOUT;
    while Instant::now() < deadline && crate::platform::windows::keysynth::chord_is_spoiled() {
        std::thread::sleep(RELEASE_POLL);
    }
}

/// Every Windows app takes plain Ctrl+V, terminals included, so there is no
/// target to name: only wait for the keyboard to leave the launcher.
fn wait_for_focus_to_leave() {
    let deadline = Instant::now() + FOCUS_TIMEOUT;
    while Instant::now() < deadline && crate::platform::windows::keysynth::self_is_foreground() {
        std::thread::sleep(FOCUS_POLL);
    }
}
