//! The UI's face, OpenMono Kinky, ships inside the exe, so it looks the same
//! on every machine. A font the user names comes from gpui's system font
//! discovery.

use std::borrow::Cow;

use gpui::App;

/// OpenMono Kinky, from the official OpenMono release (v1.002), under the
/// SIL Open Font License in `fonts/OpenMonoKinky/OFL.txt`. Regular,
/// SemiBold and Bold are the weights the UI asks for. Each is cut down to
/// Latin, Greek and the common symbols, with its ligatures taken out, by
/// `scripts/subset-mono-font.sh`; anything else falls back to a system font.
const BUNDLED: [&[u8]; 3] = [
    include_bytes!("../fonts/OpenMonoKinky/OpenMonoKinky-Regular.ttf"),
    include_bytes!("../fonts/OpenMonoKinky/OpenMonoKinky-SemiBold.ttf"),
    include_bytes!("../fonts/OpenMonoKinky/OpenMonoKinky-Bold.ttf"),
];

/// Registers the fonts that ship in the exe. A failure leaves the system
/// fonts in place, so text still draws in a fallback face.
pub fn register_bundled(cx: &App) {
    let fonts = BUNDLED.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("talaria: could not load the bundled mono font: {err}");
    }
}

pub fn ensure_family(_cx: &App, _family: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The family a font's `name` table gives, as the text system reads it:
    /// the typographic family (ID 16), else the family (ID 1), from the
    /// Windows UTF-16 records.
    fn family(font: &[u8]) -> Option<String> {
        let u16_at = |at: usize| Some(u16::from_be_bytes(font.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?));
        let tables = usize::from(u16_at(4)?);
        let record = (0..tables)
            .map(|i| 12 + i * 16)
            .find(|&at| font.get(at..at + 4) == Some(b"name".as_slice()))?;
        let name = u32_at(record + 8)? as usize;
        let count = usize::from(u16_at(name + 2)?);
        let strings = name + usize::from(u16_at(name + 4)?);
        [16, 1].into_iter().find_map(|wanted| {
            (0..count).map(|i| name + 6 + i * 12).find_map(|at| {
                if u16_at(at)? != 3 || u16_at(at + 6)? != wanted {
                    return None;
                }
                let start = strings + usize::from(u16_at(at + 10)?);
                let bytes = font.get(start..start + usize::from(u16_at(at + 8)?))?;
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units).ok()
            })
        })
    }

    #[test]
    fn every_bundled_font_is_the_mono_family_the_theme_asks_for() {
        for font in BUNDLED {
            assert_eq!(family(font).as_deref(), Some(crate::theme::PLATFORM_MONO));
        }
    }

    #[test]
    fn the_bundled_fonts_stay_small() {
        let total: usize = BUNDLED.iter().map(|font| font.len()).sum();
        assert!(total < 1_200_000, "{total} bytes of fonts in the exe");
    }
}
