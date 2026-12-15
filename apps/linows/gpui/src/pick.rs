//! Pick a local file, folder, or image using gpui's Windows dialog.
//!
//! The launcher hides while the dialog is open and returns to its retained
//! window state when the picker finishes.

use std::path::PathBuf;

use gpui::{App, Context, Task};

use crate::banner;
use crate::banner::Tone;
use crate::launcher::Launcher;

/// What the dialog is for; each has its title and its filter.
#[derive(Clone, Copy)]
enum Want {
    Folder,
    File,
    Image,
}

impl Want {
    /// The banner's lead when no dialog could open.
    fn missing(self) -> &'static str {
        match self {
            Want::Folder => "No folder dialog",
            Want::File | Want::Image => "No file dialog",
        }
    }
}

/// What the result lands in, once the dialog is down.
pub type Then = dyn FnOnce(&mut Launcher, PathBuf, &mut Context<Launcher>);

/// Open the system folder dialog with `prompt` on its accept button; `then`
/// gets the pick. Backing out is silent, no dialog at all is a banner.
pub fn folder(
    prompt: &'static str,
    cx: &mut Context<Launcher>,
    then: impl FnOnce(&mut Launcher, PathBuf, &mut Context<Launcher>) + 'static,
) {
    pick(Want::Folder, prompt, cx, Box::new(then))
}

/// Open the system file dialog, any file.
pub fn file(
    prompt: &'static str,
    cx: &mut Context<Launcher>,
    then: impl FnOnce(&mut Launcher, PathBuf, &mut Context<Launcher>) + 'static,
) {
    pick(Want::File, prompt, cx, Box::new(then))
}

/// Open the system file dialog narrowed to pictures.
pub fn image(
    prompt: &'static str,
    cx: &mut Context<Launcher>,
    then: impl FnOnce(&mut Launcher, PathBuf, &mut Context<Launcher>) + 'static,
) {
    pick(Want::Image, prompt, cx, Box::new(then))
}

fn pick(want: Want, prompt: &'static str, cx: &mut Context<Launcher>, then: Box<Then>) {
    let picked = dialog(want, prompt, cx);
    cx.spawn(async move |_, cx| {
        let picked = picked.await;
        let Some(launcher) = cx.update(|cx| crate::launcher(cx)) else {
            return;
        };
        launcher.update(cx, |launcher, cx| match picked {
            Ok(Some(path)) => then(launcher, path, cx),
            Ok(None) => {}
            Err(err) => launcher.banner.show(
                format!("{}: {err}", want.missing()),
                Tone::Error,
                banner::SHORT,
                cx,
            ),
        });
    })
    .detach();
}

/// `Ok(None)` is the user backing out; `Err` is no dialog at all.
fn dialog(want: Want, prompt: &'static str, cx: &App) -> Task<Result<Option<PathBuf>, String>> {
    let directories = matches!(want, Want::Folder);
    let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: !directories,
        directories,
        multiple: false,
        prompt: Some(prompt.into()),
    });
    cx.background_executor().spawn(async move {
        match picked.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
            Ok(Err(err)) => Err(err.to_string()),
            Err(_) => Ok(None),
        }
    })
}
