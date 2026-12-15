//! Opening what a row points at: apps, files, URLs, settings panels, and the
//! focus dance each desktop needs afterwards.

use crate::host::LauncherWindow;

/// What opening an app does when it already runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Instance {
    /// Raise its existing window, and launch only when there is none.
    Focus,
    /// Launch it again. What a second launch does is up to the app: most
    /// open a new window, a single-instance app may raise its own.
    New,
}

pub fn open_path(
    window: &dyn LauncherWindow,
    path: String,
    kind: Option<&str>,
    id: Option<&str>,
) -> Result<(), String> {
    open_path_as(window, path, kind, id, Instance::Focus)
}

/// Opens like `open_path`, but an app row launches even when it already runs.
pub fn open_new_instance(
    window: &dyn LauncherWindow,
    path: String,
    kind: Option<&str>,
    id: Option<&str>,
) -> Result<(), String> {
    open_path_as(window, path, kind, id, Instance::New)
}

fn open_path_as(
    window: &dyn LauncherWindow,
    path: String,
    kind: Option<&str>,
    #[allow(unused_variables)] id: Option<&str>,
    instance: Instance,
) -> Result<(), String> {
    // Windows classic applets: look-cmd://program[?args].
    // - `program` alone (e.g. "devmgmt.msc", "appwiz.cpl", "regedit.exe") →
    //   open::that → ShellExecuteW, which does file-association lookup. This is
    //   required for .msc / .cpl because CreateProcessW (what Command::new
    //   uses) won't launch non-executable data files directly.
    // - `program?args` (e.g. rundll32.exe with a DLL+entry) → Command::new,
    //   because ShellExecute can't argv-parse a rundll32 command line.
    if let Some(rest) = path.strip_prefix("look-cmd://") {
        window.hide();
        match rest.split_once('?') {
            Some((program, args)) => {
                let program = program.to_string();
                let args = args.to_string();
                std::thread::spawn(move || {
                    if let Err(e) = std::process::Command::new(&program)
                        .arg(&args)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                    {
                        eprintln!("[open_path] look-cmd spawn {program:?} failed: {e}");
                    }
                });
            }
            None => {
                let program = rest.to_string();
                std::thread::spawn(move || {
                    if let Err(e) = open::that(&program) {
                        eprintln!("[open_path] look-cmd open {program:?} failed: {e}");
                    }
                });
            }
        }
        return Ok(());
    }

    if kind == Some("browser") {
        window.hide();
        std::thread::spawn(move || {
            let _ = open::that(&path);
        });
        Ok(())
    } else {
        // Windows: before launching a fresh instance, try to raise an existing
        // window for the same .exe / .lnk / UWP AUMID. Must run while Talaria
        // still holds foreground - SetForegroundWindow fails after hide().
        if kind == Some("app")
            && instance == Instance::Focus
            && crate::platform::windows::window_focus::try_focus_existing(&path)
        {
            window.hide();
            return Ok(());
        }

        // Shell namespace locations (e.g. `shell:RecycleBinFolder`) aren't
        // filesystem paths - ShellExecute can't always resolve them, but
        // Explorer opens them directly.
        if path.starts_with("shell:") {
            window.hide();
            let _ = std::process::Command::new("explorer.exe")
                .arg(&path)
                .spawn();
            return Ok(());
        }

        window.hide();
        std::thread::spawn(move || {
            let _ = open::that(&path);
        });
        Ok(())
    }
}

/// Windows: `runas` launch. Blocks on the modal UAC prompt, so the shell runs
/// it off the main thread; returns only once the launch is confirmed, so usage
/// is never recorded for a declined prompt.
pub fn open_elevated(window: &dyn LauncherWindow, path: &str) -> Result<(), String> {
    window.hide();
    let (program, args) = crate::platform::windows::launch::split_target(path);
    let result = crate::platform::windows::launch::run_as_admin(program, args);
    if let Err(e) = &result {
        // Declined, refused, or the task died: don't leave Talaria hidden.
        eprintln!("[open_elevated] {e}");
        window.show();
        window.focus();
    }
    result
}

/// Ctrl+F. The same reveal the `reveal` tool action falls back to when no
/// `file_manager` is declared, so both spellings select the file rather than
/// one of them merely opening its folder.
pub fn reveal_path(path: &str) -> Result<(), String> {
    let outcome = crate::platform::windows::tools::reveal(path);

    outcome.map_err(|e| format!("Failed to reveal: {e}"))
}

pub fn get_install_method() -> String {
    crate::platform::windows::update::detect_install_method()
        .as_str()
        .to_string()
}
/// Downloads the installer and starts it. Blocks on the download, so the shell
/// runs it off the UI thread, and exits the process once this returns `Ok`.
pub fn start_windows_update(version: &str) -> Result<(), String> {
    crate::platform::windows::update::start(version)
}

// --- App launching helpers ---
