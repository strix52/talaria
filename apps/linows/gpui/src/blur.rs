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

pub use backend::{Patch, attach_window, detach, is_supported, mark, set_region, set_tint};

/// The Acrylic recipe on the frost, after WinUI's AcrylicBrush. Saturation
/// lifts the colours behind; the luminosity layer gives the desktop this
/// share of the tint's brightness while it keeps its hues, so a white window
/// behind a dark theme shows grey; the noise is grey grain at this alpha.
/// Both only move the desktop toward the tint, so the theme's readable floor
/// (worked out over the bare desktop) holds with the recipe on.
pub const ACRYLIC_SATURATION: f32 = 1.25;
pub const ACRYLIC_LUMINOSITY: f32 = 0.5;
pub const ACRYLIC_NOISE: f32 = 0.04;
