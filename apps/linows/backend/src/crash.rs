//! Last-resort crash reporting for failures the health notice can't reach.
//!
//! The health banner needs a live window; a panic during startup kills the
//! process before one exists, and a menu-launched Talaria dies as an invisible
//! no-show. The panic hook writes the panic to a crash log and, for
//! main-thread panics, shows a native dialog that doesn't depend on the
//! window.
//!
//! Out of scope: segfaults in native code (GPU drivers) never reach a Rust
//! panic hook, and loader failures (missing shared libraries) kill the
//! process before any of this runs.

use std::io::Write;
use std::path::{Path, PathBuf};

const CRASH_LOG_NAME: &str = "crash.log";
const DIALOG_TITLE: &str = "Talaria";

/// Install the panic hook. Must run first in `main` so even the shell
/// builder/setup failures are covered.
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Keep the default stderr/backtrace output for terminal launches.
        default_hook(info);

        let message = panic_message(info);
        let log_path = append_crash_log(&message);

        // Background-thread panics don't take the process down - stay quiet
        // beyond the log. A main-thread panic unwinds out of `main`, so this
        // dialog is the only thing the user would ever see.
        if std::thread::current().name() == Some("main") {
            show_native_dialog(&message, log_path.as_deref());
        }
    }));
}

/// Report a fatal failure that never reaches the panic hook. A window that
/// will not open (no layer-shell compositor, no usable GPU) returns an error
/// rather than panicking, which would otherwise leave the app running as an
/// invisible no-show - the same failure this module guards against for panics.
/// Logs the message and, on the main thread, shows the native dialog.
pub fn report_fatal(message: &str) {
    let log_path = append_crash_log(message);
    if std::thread::current().name() == Some("main") {
        let text = match log_path {
            Some(path) => format!("{message}\n\nDetails were written to:\n{}", path.display()),
            None => message.to_string(),
        };
        native_error_dialog(&text);
    }
}

fn panic_message(info: &std::panic::PanicHookInfo) -> String {
    let payload = info
        .payload()
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic");
    match info.location() {
        Some(loc) => format!("{payload} (at {loc})"),
        None => payload.to_string(),
    }
}

/// Where the app keeps what is neither config nor index: the crash log, and
/// what the shell remembers between launches.
pub fn state_dir() -> Option<PathBuf> {
    Some(crate::startup::data_dir())
}

const CRASH_LOG_BYTES: u64 = 256 * 1024;

/// Append the crash log in the data directory and return its path.
fn append_crash_log(message: &str) -> Option<PathBuf> {
    let dir = state_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(CRASH_LOG_NAME);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > CRASH_LOG_BYTES)
        && let Ok(log) = std::fs::read(&path)
    {
        let half = &log[log.len() - (CRASH_LOG_BYTES / 2) as usize..];
        let start = half.iter().position(|&b| b == b'\n').map_or(0, |at| at + 1);
        let _ = std::fs::write(&path, &half[start..]);
    }
    let unix_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    writeln!(file, "[{unix_s}] talaria {}: {message}", crate::APP_VERSION).ok()?;
    Some(path)
}

fn show_native_dialog(message: &str, log_path: Option<&Path>) {
    let text = match log_path {
        Some(path) => format!(
            "Talaria crashed: {message}\n\nDetails were written to:\n{}",
            path.display()
        ),
        None => format!("Talaria crashed: {message}"),
    };
    native_error_dialog(&text);
}

fn native_error_dialog(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::PCWSTR;

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let text_w = to_wide(text);
    let title_w = to_wide(DIALOG_TITLE);
    // MessageBoxW only needs user32.dll, so it works even when the crash is
    // the GPU backend itself failing to initialize.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_ICONERROR,
        );
    }
}
