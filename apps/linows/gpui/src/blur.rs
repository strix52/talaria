//! Behind-window blur via Windows Composition.

/// Frosted cards appear at full opacity so the blur and card stay in sync.
pub fn surfaces_fade(frosted: bool) -> bool {
    !frosted
}

/// Whether the Windows blur adapter can render the effect.
pub fn can_frost() -> bool {
    is_supported()
}

#[path = "blur/windows.rs"]
mod backend;

pub use backend::{Patch, attach_window, detach, is_supported, mark, set_region};
