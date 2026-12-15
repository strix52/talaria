//! How big the launcher is on a given screen. Shared so every shell opens the
//! same panel at the same height.

/// The compact panel's base size at 1080 logical pixels.
pub const BASE_W: f64 = 680.0;
pub const BASE_H: f64 = 440.0;

/// Scale a 1080p panel up to 1.3x on larger logical screens.
pub fn scaled_window_size(screen_h: u32, scale: f64) -> (u32, u32) {
    let ratio = screen_ratio(screen_h, scale);
    let w = (BASE_W * ratio).round() as u32;
    let h = (BASE_H * ratio).round() as u32;
    (w, h)
}

pub fn screen_ratio(screen_h: u32, scale: f64) -> f64 {
    let logical_h = screen_h as f64 / scale;
    if logical_h <= 1080.0 {
        1.0
    } else {
        // Linear from 1.0 at 1080 to 1.2 at 1440, capped at 1.3
        let r = 1.0 + (logical_h - 1080.0) / (1440.0 - 1080.0) * 0.2;
        r.min(1.3)
    }
}

/// Logical distance from the monitor's top to the centred panel.
pub fn top_offset(screen_h: u32, scale: f64) -> f64 {
    let panel_h = (BASE_H * screen_ratio(screen_h, scale)).round();
    (screen_h as f64 / scale - panel_h) / 2.0
}
