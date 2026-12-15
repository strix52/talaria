//! Windows uses gpui’s system font discovery for body text. The mono face
//! ships inside the exe, so it looks the same on every machine.

use std::borrow::Cow;

use gpui::App;

/// OpenMono Kinky, from the official OpenMono release (v1.002), under the
/// SIL Open Font License in `fonts/OpenMonoKinky/OFL.txt`. Regular,
/// SemiBold and Bold are the weights the UI asks for.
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
