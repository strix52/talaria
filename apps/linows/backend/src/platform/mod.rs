//! Platform-specific code.
//!
//! The Windows adapters live in `platform/windows`.

pub mod windows;

pub mod shared;

/// The launcher does not currently read a desktop reduce-motion preference.
pub fn reduce_motion() -> bool {
    false
}

use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;

// --- Icon resolution (cross-platform entry point + cache) ---

const ICON_CACHE_ENTRIES: usize = 1024;

#[derive(Default)]
pub struct IconCache(pub Mutex<HashMap<String, Option<String>>>);

impl IconCache {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The kind the frontend asks with for an image a block or row named.
const DECLARED_ICON_KIND: &str = "declared";

#[derive(Serialize)]
pub struct IconResult {
    pub data_url: Option<String>,
}
/// Cache icons by kind and full path.
pub fn icon_key(kind: &str, path: &str) -> String {
    format!("{kind}:{path}")
}

pub fn get_icon(cache: &IconCache, kind: &str, path: &str, id: Option<&str>) -> IconResult {
    let key = icon_key(kind, path);

    {
        let map = cache.0.lock().unwrap();
        if let Some(cached) = map.get(&key) {
            return IconResult {
                data_url: cached.clone(),
            };
        }
    }

    let data_url = if kind == DECLARED_ICON_KIND {
        // The named image IS the icon, so read it rather than ask the theme.
        shared::read_icon_file(path)
    } else {
        resolve_icon(kind, path, id)
    };

    {
        let mut map = cache.0.lock().unwrap();
        if map.len() >= ICON_CACHE_ENTRIES {
            map.clear();
        }
        map.insert(key, data_url.clone());
    }

    IconResult { data_url }
}

fn resolve_icon(kind: &str, path: &str, _id: Option<&str>) -> Option<String> {
    windows::icons::resolve(kind, path)
}

/// One blurred rectangle in window-local logical pixels. The UI sends these:
/// only it knows which surfaces are painted (the window at inner-gap 0, each
/// tile once the panes float).
#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub struct BlurRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl BlurRect {
    /// Both protocols take rectangles, so a rounded card is its middle band
    /// plus rows stepping around each corner. Rows sit inside the arc: blur
    /// past the curve would frost the gap, while a sliver short of it hides
    /// under the anti-aliased edge.
    pub fn rounded(x: i32, y: i32, width: u32, height: u32, radius: f32) -> Vec<BlurRect> {
        let inset = radius
            .min(width as f32 / 2.0)
            .min(height as f32 / 2.0)
            .floor() as i32;
        if inset <= 0 {
            return vec![BlurRect {
                x,
                y,
                width,
                height,
            }];
        }
        let band = inset as u32;
        let mut rects = vec![BlurRect {
            x,
            y: y + inset,
            width,
            height: height - band * 2,
        }];
        // Row i spans [i, i + 1) from the edge; its outer side is the tighter one.
        let indent_at = |i: i32| {
            let r = inset as f32;
            (r - (r * r - (r - i as f32).powi(2)).sqrt()).ceil() as i32
        };
        // Equal neighbours merge, so a large radius costs its steps, not its pixels.
        let mut start = 0;
        for i in 0..inset {
            let indent = indent_at(i);
            if i + 1 < inset && indent_at(i + 1) == indent {
                continue;
            }
            let rows = (i + 1 - start) as u32;
            let indent_w = indent as u32 * 2;
            if width > indent_w {
                let row = BlurRect {
                    x: x + indent,
                    y: y + start,
                    width: width - indent_w,
                    height: rows,
                };
                rects.push(row);
                rects.push(BlurRect {
                    y: y + height as i32 - start - rows as i32,
                    ..row
                });
            }
            start = i + 1;
        }
        rects
    }
}

#[cfg(test)]
mod tests {
    use super::BlurRect;

    #[test]
    fn a_square_corner_is_one_rectangle() {
        assert_eq!(BlurRect::rounded(0, 0, 10, 10, 0.0).len(), 1);
    }

    #[test]
    fn a_rounded_card_keeps_its_middle_band_and_steps_the_corners() {
        let rects = BlurRect::rounded(0, 0, 100, 50, 8.0);
        assert_eq!(
            rects[0],
            BlurRect {
                x: 0,
                y: 8,
                width: 100,
                height: 34
            }
        );
        assert!(rects.len() > 1);
        assert!(
            rects
                .iter()
                .all(|r| r.x >= 0 && r.x + r.width as i32 <= 100)
        );
        assert!(
            rects
                .iter()
                .all(|r| r.y >= 0 && r.y + r.height as i32 <= 50)
        );
    }
}

// --- Drive enumeration ---

#[derive(Serialize)]
pub struct CandidateDrive {
    pub letter: String,
    pub root: String,
}
pub fn list_candidate_drives() -> Vec<CandidateDrive> {
    windows::drives::enumerate_candidates()
        .into_iter()
        .map(|d| CandidateDrive {
            letter: d.letter,
            root: d.root,
        })
        .collect()
}
