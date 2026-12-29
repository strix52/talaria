//! The paste chord, typed into whatever window has the keyboard.
//!
//! Windows asks for no permission here: a foreground process may inject into
//! the queue, and Talaria is the foreground process right up to the hide. The one
//! thing to get right is the order.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const KEY_DOWN_BIT: i16 = -0x8000;
/// The low byte of a `VkKeyScanW` result is the virtual key, the high byte the
/// shift state the chord supplies.
const VK_MASK: u16 = 0xff;
const NO_SUCH_KEY: i16 = -1;

/// Windows Terminal, the console host, and editors take plain Ctrl+V.
pub fn send_paste() -> bool {
    let key = paste_key();
    // Typing a modifier the fingers are still on would release it for them.
    let hold_ctrl = !is_down(VK_CONTROL);
    let mut inputs = Vec::with_capacity(4);
    if hold_ctrl {
        inputs.push(key_input(VK_CONTROL, false));
    }
    inputs.push(key_input(key, false));
    inputs.push(key_input(key, true));
    if hold_ctrl {
        inputs.push(key_input(VK_CONTROL, true));
    }

    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } as usize;
    if sent == inputs.len() {
        return true;
    }
    // The queue takes the events in order, so a short insert can stop with a
    // key logically down and no release behind it. Only those need one.
    release_outstanding(&inputs[..sent.min(inputs.len())]);
    false
}

fn release_outstanding(inserted: &[INPUT]) {
    let mut down: Vec<VIRTUAL_KEY> = Vec::new();
    for input in inserted {
        let key = unsafe { input.Anonymous.ki };
        if key.dwFlags & KEYEVENTF_KEYUP == KEYEVENTF_KEYUP {
            down.retain(|held| *held != key.wVk);
        } else {
            down.push(key.wVk);
        }
    }
    if down.is_empty() {
        return;
    }
    let ups: Vec<INPUT> = down.iter().rev().map(|key| key_input(*key, true)).collect();
    let _ = unsafe { SendInput(&ups, std::mem::size_of::<INPUT>() as i32) };
}

/// A key still held that would turn the paste chord into another one.
/// Ctrl is not here: the chord uses it.
pub fn chord_is_spoiled() -> bool {
    [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(is_down)
}

/// The window with the keyboard, as a number to compare with a later one.
pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

pub fn self_is_foreground() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == std::process::id()
}

/// The key that types "v" on the active layout, which is elsewhere on Dvorak
/// and Colemak.
fn paste_key() -> VIRTUAL_KEY {
    let scan = unsafe { VkKeyScanW('v' as u16) };
    if scan == NO_SUCH_KEY {
        return VK_V;
    }
    VIRTUAL_KEY(scan as u16 & VK_MASK)
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) & KEY_DOWN_BIT != 0 }
}

fn key_input(key: VIRTUAL_KEY, release: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if release {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    }
}
