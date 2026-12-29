//! The Win32 side of clipboard history: hear a copy, read it, write one back.
//!
//! The policy (what is kept, for how long) lives in `crate::clipboard_history`.
//! This file only knows formats.

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, MSG,
    PostThreadMessageW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE, WM_QUIT,
};
use windows::core::{PCWSTR, PWSTR, w};

use super::clipboard::{CF_HDROP, set_clipboard_data, set_hdrop, set_text};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;

/// Apps often place formats one at a time, reopening the clipboard for each.
/// Reading at the first notice would race them for it.
const SETTLE: Duration = Duration::from_millis(60);
const OPEN_TRIES: u32 = 12;
const OPEN_RETRY: Duration = Duration::from_millis(25);

/// The most a clip may weigh before it is read at all.
pub(crate) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_PNG_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const MAX_DIB_BYTES: usize = 160 * 1024 * 1024;

/// What one copy held, still in the clipboard's own encoding.
pub(crate) enum RawClip {
    Text(String),
    Png(Vec<u8>),
    /// A `BITMAPINFO` and its pixels, with no file header.
    Dib(Vec<u8>),
}

pub(crate) struct Captured {
    pub clip: RawClip,
    pub app: Option<String>,
}

struct Formats {
    png: u32,
    /// On everything history itself writes, so a paste is not a new copy.
    own: u32,
    /// Password managers and Windows' own convention for "do not record".
    exclude: u32,
    ignore: u32,
    can_include: u32,
}

impl Formats {
    fn register() -> Self {
        let register = |name: PCWSTR| unsafe { RegisterClipboardFormatW(name) };
        Self {
            png: register(w!("PNG")),
            own: register(w!("TalariaClipboardHistory")),
            exclude: register(w!("ExcludeClipboardContentFromMonitorProcessing")),
            ignore: register(w!("Clipboard Viewer Ignore")),
            can_include: register(w!("CanIncludeInClipboardHistory")),
        }
    }
}

/// A listening thread. Dropping it stops the thread.
pub(crate) struct Watch {
    thread_id: u32,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Hears every copy until the returned `Watch` is dropped. `wanted` is asked
/// before the clipboard is opened. The thread sleeps between copies.
pub(crate) fn watch(
    wanted: impl Fn() -> bool + Send + 'static,
    out: Sender<Captured>,
) -> Result<Watch, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("clipboard-watch".into())
        .spawn(move || listen(wanted, out, ready_tx))
        .map_err(|e| format!("clipboard thread failed: {e}"))?;
    let thread_id = ready_rx
        .recv()
        .map_err(|_| "clipboard thread ended early".to_string())??;
    Ok(Watch { thread_id })
}

fn listen(wanted: impl Fn() -> bool, out: Sender<Captured>, ready: Sender<Result<u32, String>>) {
    // WM_CLIPBOARDUPDATE is posted, not sent, so the loop below sees it and
    // the stock STATIC class is enough: no window procedure to register.
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Talaria clipboard"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    };
    let window = match window {
        Ok(window) => window,
        Err(e) => {
            let _ = ready.send(Err(format!("clipboard window failed: {e}")));
            return;
        }
    };
    if let Err(e) = unsafe { AddClipboardFormatListener(window) } {
        let _ = unsafe { DestroyWindow(window) };
        let _ = ready.send(Err(format!("clipboard listener failed: {e}")));
        return;
    }
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    let formats = Formats::register();
    let mut seen = unsafe { GetClipboardSequenceNumber() };
    let mut msg = MSG::default();
    // 0 is WM_QUIT, -1 an error; both end the thread.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message != WM_CLIPBOARDUPDATE || !wanted() {
            continue;
        }
        std::thread::sleep(SETTLE);
        // One copy can send several notices. The first read answers them all.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence == seen {
            continue;
        }
        seen = sequence;
        if let Some(captured) = capture(&formats, window)
            && out.send(captured).is_err()
        {
            break;
        }
    }
    let _ = unsafe { RemoveClipboardFormatListener(window) };
    let _ = unsafe { DestroyWindow(window) };
}

fn capture(formats: &Formats, window: HWND) -> Option<Captured> {
    let _open = Opened::new(Some(window)).ok()?;
    if is_private(formats) {
        return None;
    }
    let app = owner_app();
    let files = has(CF_HDROP);
    // Text wins over a picture of the same text: a spreadsheet offers both.
    // A file list carries its paths as text, and is not worth a clip.
    if !files && let Some(text) = read_text() {
        return Some(Captured {
            clip: RawClip::Text(text),
            app,
        });
    }
    let clip = if let Some(png) = read(formats.png, MAX_PNG_BYTES) {
        RawClip::Png(png)
    } else {
        RawClip::Dib(read(CF_DIB, MAX_DIB_BYTES)?)
    };
    Some(Captured { clip, app })
}

fn is_private(formats: &Formats) -> bool {
    has(formats.own)
        || has(formats.exclude)
        || has(formats.ignore)
        || (has(formats.can_include)
            && read(formats.can_include, 64)
                .is_none_or(|bytes| bytes.iter().take(4).all(|byte| *byte == 0)))
}

fn has(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

fn read_text() -> Option<String> {
    let bytes = read(CF_UNICODETEXT, MAX_TEXT_BYTES)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    (!text.trim().is_empty()).then_some(text)
}

/// One format's bytes, or `None` when it is missing, empty or over `max`.
/// The clipboard must be open.
fn read(format: u32, max: usize) -> Option<Vec<u8>> {
    if !has(format) {
        return None;
    }
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);
        if size == 0 || size > max {
            return None;
        }
        let ptr = GlobalLock(memory) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

/// The file stem of the program that copied, when Windows will say.
fn owner_app() -> Option<String> {
    unsafe {
        let owner = GetClipboardOwner().ok()?;
        let mut pid = 0u32;
        GetWindowThreadProcessId(owner, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        named.ok()?;
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        Path::new(&path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
    }
}

/// The clipboard, open. Closes on every way out.
struct Opened;

impl Opened {
    fn new(window: Option<HWND>) -> Result<Self, String> {
        let mut last = String::new();
        for attempt in 0..OPEN_TRIES {
            if attempt > 0 {
                std::thread::sleep(OPEN_RETRY);
            }
            match unsafe { OpenClipboard(window) } {
                Ok(()) => return Ok(Self),
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("The clipboard is in use: {last}"))
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Puts one clip back, marked as history's own.
fn write(fill: impl FnOnce(&Formats) -> Result<(), String>) -> Result<(), String> {
    let formats = Formats::register();
    let _open = Opened::new(None)?;
    unsafe { EmptyClipboard() }.map_err(|e| format!("EmptyClipboard failed: {e}"))?;
    // First, so that a listener never sees the content without the mark.
    unsafe { set_clipboard_data(formats.own, 1, |ptr| *ptr = 1) }?;
    fill(&formats)
}

pub(crate) fn write_text(text: &str) -> Result<(), String> {
    write(|_| unsafe { set_text(text) })
}

/// Image files, plus their paths on one line. A terminal can only take the
/// text, and a line break there would run whatever was typed before it.
pub(crate) fn write_files(paths: &[String]) -> Result<(), String> {
    write(|_| unsafe {
        set_hdrop(paths)?;
        set_text(&paths_as_text(paths))
    })
}

fn paths_as_text(paths: &[String]) -> String {
    paths
        .iter()
        .map(|path| {
            if path.contains(' ') {
                format!("\"{path}\"")
            } else {
                path.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A picture as PNG for the apps that keep transparency, and as a bitmap for
/// the rest.
pub(crate) fn write_picture(png: &[u8], dib: &[u8]) -> Result<(), String> {
    write(|formats| unsafe {
        let copy = |bytes: &[u8], ptr: *mut u8| {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        };
        set_clipboard_data(formats.png, png.len(), |ptr| copy(png, ptr))?;
        set_clipboard_data(CF_DIB, dib.len(), |ptr| copy(dib, ptr))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_go_on_one_line_and_only_spaces_are_quoted() {
        let paths = [r"C:\a\1.png".to_string(), r"C:\b c\2.png".to_string()];
        assert_eq!(paths_as_text(&paths), r#"C:\a\1.png "C:\b c\2.png""#);
    }
}
