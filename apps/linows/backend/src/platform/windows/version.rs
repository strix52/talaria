//! Read an executable's version from the Win32 VERSION resource.
//!
//! Mirrors what Explorer's Properties dialog shows on the Details tab and
//! what the macOS preview pane shows for `.app` bundles. Used by the
//! launcher's right-side preview to display "Version: 137.0.7204.92" under
//! a focused app result.
//!
//! Path handling:
//! - `.lnk` shortcuts are resolved to their target `.exe` via `IShellLinkW`
//!   (Start Menu entries are .lnk-based).
//! - `shell:AppsFolder\<AUMID>` (UWP) returns None - version lives in the
//!   AppX package manifest, not in a queryable file resource. Adding it
//!   needs a WinRT roundtrip; skipped for now.
//! - Anything else is fed straight to `GetFileVersionInfoW`.
//!
//! We pull the binary `VS_FIXEDFILEINFO` block (the `"\\"` subblock) rather
//! than the string `\StringFileInfo\<lang-codepage>\ProductVersion` path,
//! because the latter requires picking the right translation entry first
//! and many apps ship only the numeric block anyway. `Major.Minor.Build`
//! is the format Explorer shows; we trim a trailing `.0` revision.

use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::core::PCWSTR;

use super::window_focus::resolve_lnk_target;

pub(crate) fn read(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }

    // UWP entries don't expose a Win32 version resource on the AUMID path.
    if trimmed.starts_with("shell:") {
        return None;
    }

    let normalized = trimmed.replace('/', "\\");
    let target = if normalized.to_lowercase().ends_with(".lnk") {
        resolve_lnk_target(&normalized)?
    } else {
        normalized
    };

    read_fixed_file_info(&target)
}

fn read_fixed_file_info(path: &str) -> Option<String> {
    // GetFileVersionInfoW needs a null-terminated UTF-16 buffer kept alive
    // for the whole call chain.
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let pcwstr = PCWSTR(wide.as_ptr());

    unsafe {
        let size = GetFileVersionInfoSizeW(pcwstr, None);
        if size == 0 {
            return None;
        }

        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(pcwstr, None, size, buf.as_mut_ptr() as *mut _).ok()?;

        // "\\" pulls the root VS_FIXEDFILEINFO block - numeric version,
        // language-agnostic. Available on virtually every Win32 binary
        // that ships any version resource at all.
        let root: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        let ok = VerQueryValueW(
            buf.as_ptr() as *const _,
            PCWSTR(root.as_ptr()),
            &mut ptr,
            &mut len,
        );
        if !ok.as_bool()
            || ptr.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }

        let info = &*(ptr as *const VS_FIXEDFILEINFO);
        let ms = info.dwFileVersionMS;
        let ls = info.dwFileVersionLS;
        let major = (ms >> 16) & 0xFFFF;
        let minor = ms & 0xFFFF;
        let build = (ls >> 16) & 0xFFFF;
        let revision = ls & 0xFFFF;

        // All-zero version resource → don't show "0.0.0" in the UI.
        if (major | minor | build | revision) == 0 {
            return None;
        }

        // Trim trailing zero revision - Explorer's Details tab does the same.
        let formatted = if revision == 0 {
            format!("{major}.{minor}.{build}")
        } else {
            format!("{major}.{minor}.{build}.{revision}")
        };
        Some(formatted)
    }
}
