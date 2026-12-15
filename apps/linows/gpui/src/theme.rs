//! The look, resolved from `~/.talaria/config`: a preset names the palette, the
//! `ui_*` keys the user owns override it, and `custom` is the keys alone.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, RwLock};

use gpui::{
    Bounds, BoxShadow, Hsla, Pixels, Rgba, SharedString, Size, Styled, hsla, point, px, size,
};
use linows_backend::config;
use linows_backend::geometry;
use palette::IntoColor;

pub const FONT_SIZE_DEFAULT: f32 = 14.0;

/// The launcher's logical size, refitted on every summon (`fit_window`).
/// Starts at the 1440p rung, the size before the first fit.
static WINDOW_SIZE: RwLock<(f32, f32)> = RwLock::new((816.0, 528.0));

/// Scale the panel for the current screen.
pub fn fit_window(screen_h: f32) {
    let size = scaled_size(screen_h);
    *WINDOW_SIZE.write().unwrap_or_else(|p| p.into_inner()) = size;
}

fn scaled_size(screen_h: f32) -> (f32, f32) {
    let ratio = geometry::screen_ratio(screen_h.round() as u32, 1.0);
    (
        (geometry::BASE_W * ratio).round() as f32,
        (geometry::BASE_H * ratio).round() as f32,
    )
}

pub fn window_w() -> f32 {
    WINDOW_SIZE.read().unwrap_or_else(|p| p.into_inner()).0
}

pub fn window_h() -> f32 {
    WINDOW_SIZE.read().unwrap_or_else(|p| p.into_inner()).1
}

// Every themed radius is the macOS base times the surface scale.
const TILE_RADIUS_BASE: f32 = 12.0;
const BAR_RADIUS_BASE: f32 = 10.0;
const CONTROL_RADIUS_BASE: f32 = 8.0;
const CHIP_RADIUS_BASE: f32 = 6.0;
/// The accent's share in the tile behind a user-declared row's icon, and in
/// the ring around it: the webview's `--declared-fill` and `--declared-ring`.
const DECLARED_FILL_ALPHA: f32 = 0.16;
const DECLARED_RING_ALPHA: f32 = 0.32;

pub const CONTENT_PADDING: f32 = 14.0;
pub const INPUT_PADDING_X: f32 = 12.0;
pub const INPUT_PADDING_Y: f32 = 14.0;
pub const TOP_ROW_HEIGHT: f32 = 26.0;
pub const SEARCH_GAP: f32 = 10.0;
pub const SEARCH_ICON: f32 = 16.0;
pub const ROW_HEIGHT: f32 = 48.0;
pub const ROW_PADDING_X: f32 = 10.0;
pub const ROW_SPACING: f32 = 4.0;
/// A row and the gap under it, the uniform list's item: macOS stacks its
/// rows 4 apart and the webview gives each a 4 px margin.
pub const ROW_PITCH: f32 = ROW_HEIGHT + ROW_SPACING;
/// The hairline between rows: `.result-row::after`, the divider colour at
/// this opacity, hidden under the selection and after the last row.
pub const ROW_DIVIDER_H: f32 = 1.0;
const ROW_DIVIDER_OPACITY: f32 = 0.8;
pub const ICON_CHIP: f32 = 28.0;
pub const CHIP_PADDING_Y: f32 = 1.0;
pub const CARET_WIDTH: f32 = 1.5;
/// Caret height as a share of the font size.
pub const CARET_HEIGHT: f32 = 1.2;

// Floating layout: the gap is every seam, bar to tiles and tile to tile.
pub const ROW_INSET: f32 = 6.0;
pub const HINT_INSET: f32 = 4.0;
pub const HINT_INSET_BOTTOM: f32 = 2.0;
/// The leading of every small label, hint and info line (the webview's
/// `line-height: 1.2` on `.hint-bar`, `.ctl-label` and the info rows).
pub const LABEL_LINE_HEIGHT: f32 = 1.2;
const SHADOW_OFFSET_Y: f32 = 3.0;
const SHADOW_BLUR: f32 = 7.0;
const SHADOW_ALPHA: f32 = 0.25;
/// The glass edge, inside the hairline border: a faint line along the top and
/// a soft glow under it, as light catches a pane. No second rim all round:
/// with the border it read as a heavy double frame.
/// White on a dark face. A light face takes a faint dark line instead: a
/// white one vanishes into paper.
const TOP_LINE_ALPHA: f32 = 0.1;
const TOP_LINE_ALPHA_ON_LIGHT: f32 = 0.1;
const TOP_GLOW_OFFSET_Y: f32 = 10.0;
const TOP_GLOW_BLUR: f32 = 22.0;
const TOP_GLOW_ALPHA: f32 = 0.05;
const TOP_GLOW_ALPHA_ON_LIGHT: f32 = 0.25;
const DIVIDER_ALPHA: f32 = 0.32;

/// Windows 11's dark glass: a neutral near-black face, white text and a
/// hairline edge, so the frost behind it is what colours the panel.
pub const DEFAULT_THEME: &str = "glass";
pub const CUSTOM_THEME: &str = "custom";
pub const BG_IMAGE_KEY: &str = "ui_bg_image";
pub const BG_LAYOUT_KEY: &str = "ui_bg_layout";
pub const BG_OPACITY_KEY: &str = "ui_bg_opacity";
pub const BG_BLUR_KEY: &str = "ui_bg_blur";
pub const DEFAULT_BG_OPACITY: f32 = 0.62;
pub const DEFAULT_BG_BLUR: f32 = 10.3;
/// Behind-window frost, drawn by Windows behind each card. Unset means on.
pub const COMPOSITOR_BLUR_KEY: &str = "ui_compositor_blur";
const ANIMATIONS_KEY: &str = "animations_enabled";
/// The hint lines and the author link, on unless the user turned them off.
const HINTS_KEY: &str = "hints_enabled";
/// No fallback: the default text is written in the config file, so
/// `search_placeholder=` or no line at all shows none.
const PLACEHOLDER_KEY: &str = "search_placeholder";
const BLUR_OPACITY_KEY: &str = "ui_blur_opacity";
const BLUR_STYLE_KEY: &str = "ui_blur_style";
/// The old "Acrylic" styles. They saved a Blur Opacity under the theme's
/// floor, so a config that still names one is raised to the floor.
pub const RETIRED_BLUR_STYLES: [&str; 2] = ["balanced", "soft"];
/// The Blur Opacity the high-contrast style wrote before the glass pass. It meant
/// "the default", so a saved 0.95 reads as unset and gets today's default.
const OLD_DEFAULT_BLUR_OPACITY: f32 = 0.95;
/// Where frost shows through, a card's whole face (tint and control fill
/// together) is Tint Opacity times Blur Opacity. The default aims the face
/// at about 60%, then rises per theme until the text reads; see
/// [`glass_floor`]. A card with nothing behind it keeps Tint Opacity alone.
pub const DEFAULT_BLUR_OPACITY: f32 = 0.62;
/// The contrast the default glass keeps against the worst desktop behind it:
/// white under a dark theme, black under a light one. Body and secondary
/// text need 4.5:1, the faint hint text 3:1 (WCAG AA).
const GLASS_TEXT_CONTRAST: f32 = 4.5;
const GLASS_FAINT_CONTRAST: f32 = 3.0;
/// The accent draws glyphs and the selection bar: graphics, so 3:1.
const GLASS_ACCENT_CONTRAST: f32 = 3.0;
/// The bar at the selected row's leading edge, Windows 11's list indicator.
pub const SELECTION_BAR_W: f32 = 3.0;
pub const SELECTION_BAR_H: f32 = 18.0;
/// The search field's selected text: the accent, washed.
const TEXT_SELECTION_ALPHA: f32 = 0.22;
/// A key chip's fill, the text colour washed: the 3% control fill left the
/// chip invisible on the glass.
const KEY_FILL_ALPHA: f32 = 0.09;
pub const DEFAULT_TINT_OPACITY: f32 = 0.96;
pub const DEFAULT_FONT_OPACITY: f32 = 0.96;
/// A 1 px low-alpha hairline, as Windows 11 draws round a flyout.
pub const DEFAULT_BORDER_OPACITY: f32 = 0.14;
pub const DEFAULT_BORDER_THICKNESS: f32 = 1.0;
pub const DEFAULT_RADIUS_SCALE: f32 = 1.5;
pub const DEFAULT_INNER_GAP: f32 = 7.0;
/// "Let the theme decide", the config's spelling of no family.
pub const SYSTEM_FONT: &str = "system-ui";
/// Kindle reads as paper, so it asks for a serif.
const KINDLE_FONT: &str = "Noto Serif";
/// Bundled in the exe (see `fonts.rs`), so it never falls back on Windows.
/// Every theme but Kindle reads in it, body text included, unless the user
/// names another font.
pub(crate) const PLATFORM_MONO: &str = "OpenMono Kinky";

/// One preset's palette, plus the triplets the config is seeded with.
#[derive(Clone)]
struct Preset {
    id: &'static str,
    tint: [f32; 3],
    font: [f32; 3],
    border: [f32; 3],
    /// Set only by the presets whose transparency is their whole look.
    opacities: Option<[f32; 3]>,
    secondary: Rgba,
    muted: Rgba,
    panel: Rgba,
    control: Rgba,
    selection: Rgba,
    accent: Rgba,
    /// Success, warning, danger: the semantic trio theme.css gives every
    /// dark preset alike, and Kindle and Liquid their own.
    semantic: [Rgba; 3],
    /// Text on an accent or danger fill (`--on-accent-color`).
    on_accent: Rgba,
    serif: bool,
}

fn c(r: u8, g: u8, b: u8, a: f32) -> Rgba {
    Rgba::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}

/// The macOS SyntaxHighlighter palette: keyword, string, comment, number.
/// `--color-success`, `--color-warning`, `--color-danger` of the dark presets.
fn semantic_dark() -> [Rgba; 3] {
    [
        c(166, 227, 161, 1.0),
        c(250, 179, 135, 1.0),
        c(243, 139, 168, 1.0),
    ]
}

fn semantic_paper() -> [Rgba; 3] {
    [c(41, 107, 56, 1.0), c(133, 89, 8, 1.0), c(158, 38, 33, 1.0)]
}

fn semantic_liquid() -> [Rgba; 3] {
    [
        c(102, 219, 168, 1.0),
        c(255, 199, 107, 1.0),
        c(255, 117, 133, 1.0),
    ]
}

/// Ink on paper: the same four, darkened for Kindle.
/// What a custom theme derives around the user's own colours, the macOS
/// ThemeStore fallbacks: text tones dimmed from the font colour, neutral
/// fills, the accent as the font colour itself.
const CUSTOM_SECONDARY_FACTOR: f32 = 0.82;
const CUSTOM_MUTED_FACTOR: f32 = 0.64;
const CUSTOM_ACCENT_ALPHA: f32 = 0.95;
/// Ink on a light custom accent, the dark presets' panel tone.
const ON_LIGHT_ACCENT: [f32; 3] = [0.10, 0.10, 0.12];

fn luminance(c: Rgba) -> f32 {
    0.2126 * c.color.red + 0.7152 * c.color.green + 0.0722 * c.color.blue
}

/// Ink that reads on a solid fill: the dark presets' panel tone on a light
/// one, white on a dark one.
pub fn on_fill(fill: Rgba) -> Rgba {
    if luminance(fill) > 0.5 {
        Rgba::new(
            ON_LIGHT_ACCENT[0],
            ON_LIGHT_ACCENT[1],
            ON_LIGHT_ACCENT[2],
            1.0,
        )
    } else {
        Rgba::new(1.0, 1.0, 1.0, 1.0)
    }
}

/// The pole a scrim under `text` leans to: black under light text, white
/// under dark, so the ink keeps its contrast in light themes.
pub fn scrim_for(text: Rgba) -> Rgba {
    let pole = if luminance(text) > 0.5 { 0.0 } else { 1.0 };
    Rgba::new(pole, pole, pole, 1.0)
}

/// The font colour dimmed towards black, or lightened towards white when
/// the text is dark (ThemeStore.dimmableColor).
fn dimmed(text: Rgba, factor: f32) -> Rgba {
    let (r, g, b) = (text.color.red, text.color.green, text.color.blue);
    if luminance(text) > 0.5 {
        Rgba::new(r * factor, g * factor, b * factor, text.alpha)
    } else {
        let lift = |c: f32| c + (1.0 - c) * (1.0 - factor);
        Rgba::new(lift(r), lift(g), lift(b), text.alpha)
    }
}

/// The custom palette: the preset's slots, filled from `text`. The accent
/// is the text colour, so what sits on it takes the opposite pole.
fn custom_preset(text: Rgba) -> Preset {
    let accent = Rgba::new(
        text.color.red,
        text.color.green,
        text.color.blue,
        CUSTOM_ACCENT_ALPHA,
    );
    let on_accent = on_fill(accent);
    Preset {
        id: CUSTOM_THEME,
        tint: [0.0; 3],
        font: [0.0; 3],
        border: [0.0; 3],
        opacities: None,
        secondary: dimmed(text, CUSTOM_SECONDARY_FACTOR),
        muted: dimmed(text, CUSTOM_MUTED_FACTOR),
        panel: Rgba::new(0.10, 0.10, 0.12, 0.30),
        control: Rgba::new(0.18, 0.18, 0.20, 0.30),
        selection: Rgba::new(0.50, 0.50, 0.58, 0.25),
        accent,
        semantic: [
            Rgba::new(0.65, 0.90, 0.62, 1.0),
            Rgba::new(0.96, 0.86, 0.66, 1.0),
            Rgba::new(0.94, 0.50, 0.55, 1.0),
        ],
        on_accent,
        serif: false,
    }
}

/// Built on demand: palette's colour type has no const constructor, and this
/// runs once per config load.
fn presets() -> Vec<Preset> {
    vec![
        // The text tones sit close to white: on a thin dark face over a bright
        // desktop, every step down in brightness costs face opacity.
        Preset {
            id: "glass",
            tint: [0.06, 0.06, 0.07],
            font: [1.0, 1.0, 1.0],
            border: [1.0, 1.0, 1.0],
            opacities: Some([DEFAULT_TINT_OPACITY, 1.0, DEFAULT_BORDER_OPACITY]),
            secondary: c(238, 238, 241, 1.0),
            muted: c(196, 196, 202, 1.0),
            panel: c(255, 255, 255, 0.03),
            control: c(255, 255, 255, 0.03),
            selection: c(255, 255, 255, 0.12),
            // Windows' light accent on dark, a step paler: #60CDFF fell to
            // 2.98:1 on the thin face over a white desktop.
            accent: c(153, 235, 255, 1.0),
            semantic: semantic_dark(),
            on_accent: c(0, 31, 43, 1.0),
            serif: false,
        },
        Preset {
            id: "catppuccin",
            tint: [0.12, 0.12, 0.18],
            // Near-white tones, as Glass has: the half-opaque grey fill and
            // the dimmer text kept the face at 0.87, a solid box.
            font: [0.98, 0.98, 1.0],
            border: [0.58, 0.58, 0.65],
            opacities: None,
            secondary: c(232, 236, 250, 1.0),
            muted: c(200, 207, 230, 0.82),
            panel: c(49, 50, 68, 0.5),
            control: c(205, 214, 244, 0.04),
            // Catppuccin blue: the old grey wash sat 1.07:1 from the row
            // beside it over a white desktop.
            selection: c(137, 180, 250, 0.22),
            accent: c(137, 180, 250, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "tokyo-night",
            tint: [0.1, 0.11, 0.15],
            font: [0.84, 0.87, 0.96],
            border: [0.66, 0.69, 0.84],
            opacities: None,
            secondary: c(189, 204, 230, 1.0),
            muted: c(143, 163, 199, 0.78),
            panel: c(15, 23, 46, 0.38),
            control: c(36, 43, 71, 0.34),
            selection: c(97, 120, 184, 0.28),
            accent: c(133, 184, 250, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "rose-pine",
            tint: [0.1, 0.09, 0.14],
            font: [0.95, 0.93, 0.91],
            border: [0.88, 0.87, 0.96],
            opacities: None,
            secondary: c(224, 214, 207, 1.0),
            muted: c(189, 178, 168, 0.78),
            panel: c(33, 28, 43, 0.38),
            control: c(51, 46, 64, 0.34),
            selection: c(148, 133, 168, 0.28),
            accent: c(184, 156, 199, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "gruvbox",
            // Gruvbox's hard background and brighter cream tones: the grey
            // background and brown fill kept the face at 0.83.
            tint: [0.11, 0.12, 0.13],
            font: [1.0, 0.97, 0.9],
            border: [0.92, 0.86, 0.7],
            opacities: None,
            secondary: c(244, 232, 200, 1.0),
            muted: c(216, 200, 160, 0.78),
            panel: c(36, 28, 23, 0.38),
            control: c(251, 241, 199, 0.04),
            selection: c(250, 189, 47, 0.18),
            accent: c(219, 184, 102, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "dracula",
            tint: [0.16, 0.16, 0.21],
            font: [0.97, 0.97, 0.98],
            border: [0.97, 0.97, 0.95],
            opacities: None,
            secondary: c(235, 222, 250, 1.0),
            muted: c(196, 189, 217, 0.78),
            panel: c(28, 25, 46, 0.38),
            control: c(54, 51, 77, 0.34),
            selection: c(158, 133, 201, 0.28),
            accent: c(163, 191, 250, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "kanagawa",
            tint: [0.09, 0.09, 0.11],
            font: [0.94, 0.85, 0.57],
            border: [0.86, 0.84, 0.73],
            opacities: None,
            secondary: c(204, 199, 168, 1.0),
            muted: c(168, 161, 128, 0.78),
            panel: c(25, 31, 36, 0.38),
            control: c(46, 51, 61, 0.34),
            selection: c(128, 122, 97, 0.28),
            accent: c(117, 166, 209, 1.0),
            semantic: semantic_dark(),
            on_accent: c(30, 30, 46, 1.0),
            serif: false,
        },
        Preset {
            id: "kindle",
            tint: [0.97, 0.95, 0.9],
            font: [0.13, 0.12, 0.1],
            border: [0.42, 0.38, 0.32],
            opacities: Some([0.93, 1.0, 0.26]),
            secondary: c(61, 56, 48, 1.0),
            muted: c(77, 71, 61, 1.0),
            panel: c(255, 252, 245, 0.55),
            control: c(217, 209, 194, 0.55),
            selection: c(61, 56, 48, 0.16),
            accent: c(46, 43, 38, 1.0),
            semantic: semantic_paper(),
            on_accent: c(247, 242, 230, 1.0),
            serif: true,
        },
        Preset {
            id: "liquid",
            tint: [0.1, 0.13, 0.2],
            font: [0.98, 0.98, 1.0],
            border: [1.0, 1.0, 1.0],
            opacities: Some([0.78, 1.0, 0.1]),
            secondary: c(219, 227, 242, 1.0),
            muted: c(184, 196, 222, 1.0),
            panel: c(158, 184, 235, 0.1),
            control: c(168, 194, 240, 0.12),
            // A light wash and a pale accent: the old 58% blue selection
            // kept the selected row unreadable at any face Liquid can show.
            selection: c(102, 153, 255, 0.25),
            // Pale enough that the bar reads 3.3:1 on the selected row, not
            // a hair over 3.
            accent: c(176, 220, 255, 1.0),
            semantic: semantic_liquid(),
            on_accent: c(10, 18, 33, 1.0),
            serif: false,
        },
    ]
}

static PRESETS: LazyLock<Vec<Preset>> = LazyLock::new(presets);

/// `id`'s preset, the default's for an unknown id. System is built from
/// what Windows says now.
fn preset(id: &str) -> Cow<'static, Preset> {
    if id == SYSTEM_THEME {
        return Cow::Owned(system_preset(system_look()));
    }
    Cow::Borrowed(
        PRESETS
            .iter()
            .find(|p| p.id == id)
            .or_else(|| PRESETS.iter().find(|p| p.id == DEFAULT_THEME))
            .expect("the default preset exists"),
    )
}

/// Follows Windows: its light or dark app mode and its accent colour.
pub const SYSTEM_THEME: &str = "system";

/// What Windows says about its look: light or dark apps, and the accent
/// with the shades it derives from it, in the order the System theme tries
/// them (the accent, then three steps paler on dark or darker on light).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemLook {
    pub light: bool,
    pub accents: [[u8; 3]; 4],
}

/// Windows 11's own default accent, darkened for light mode (#005FB8):
/// where Windows gives no shade that reads.
const SYSTEM_LIGHT_ACCENT: (u8, u8, u8) = (0, 95, 184);

static SYSTEM_LOOK: RwLock<Option<SystemLook>> = RwLock::new(None);

/// The look as last read, read now if never.
fn system_look() -> Option<SystemLook> {
    if let Some(look) = *SYSTEM_LOOK.read().unwrap_or_else(|p| p.into_inner()) {
        return Some(look);
    }
    let look = read_system_look();
    *SYSTEM_LOOK.write().unwrap_or_else(|p| p.into_inner()) = look;
    look
}

/// Reads the look again and says whether it moved since the last read, so
/// a summon can follow a mode or accent change made while Talaria was hidden.
pub fn system_look_moved() -> bool {
    let look = read_system_look();
    let mut last = SYSTEM_LOOK.write().unwrap_or_else(|p| p.into_inner());
    let moved = last.is_some() && *last != look;
    *last = look;
    moved
}

fn read_system_look() -> Option<SystemLook> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let settings = UISettings::new().ok()?;
    let rgb = |kind| {
        settings
            .GetColorValue(kind)
            .ok()
            .map(|colour| [colour.R, colour.G, colour.B])
    };
    // Windows paints app backgrounds white in light mode and black in dark.
    let [r, g, b] = rgb(UIColorType::Background)?;
    let light = u32::from(r) + u32::from(g) + u32::from(b) > 3 * 128;
    let shades = if light {
        [
            UIColorType::AccentDark1,
            UIColorType::AccentDark2,
            UIColorType::AccentDark3,
        ]
    } else {
        [
            UIColorType::AccentLight1,
            UIColorType::AccentLight2,
            UIColorType::AccentLight3,
        ]
    };
    Some(SystemLook {
        light,
        accents: [
            rgb(UIColorType::Accent)?,
            rgb(shades[0])?,
            rgb(shades[1])?,
            rgb(shades[2])?,
        ],
    })
}

/// The System palette: dark glass as Glass draws it, or Windows 11's light
/// glass with a dark rim, each with the first shade of the Windows accent
/// that reads without thickening the glass more than any other shade. With
/// no look (Windows did not answer), plain Glass under the System name.
fn system_preset(look: Option<SystemLook>) -> Preset {
    let glass = PRESETS
        .iter()
        .find(|p| p.id == DEFAULT_THEME)
        .expect("the default preset exists");
    let Some(look) = look else {
        return Preset {
            id: SYSTEM_THEME,
            ..glass.clone()
        };
    };
    let mut preset = if look.light {
        Preset {
            id: SYSTEM_THEME,
            tint: [0.96, 0.96, 0.97],
            font: [0.0, 0.0, 0.0],
            border: [0.0, 0.0, 0.0],
            // A light rim: the dark hairline at the default 14% read heavy.
            opacities: Some([DEFAULT_TINT_OPACITY, DEFAULT_FONT_OPACITY, 0.09]),
            secondary: c(60, 60, 60, 1.0),
            muted: c(100, 100, 100, 1.0),
            panel: c(255, 255, 255, 0.5),
            control: c(255, 255, 255, 0.05),
            selection: c(0, 0, 0, 0.1),
            accent: c(
                SYSTEM_LIGHT_ACCENT.0,
                SYSTEM_LIGHT_ACCENT.1,
                SYSTEM_LIGHT_ACCENT.2,
                1.0,
            ),
            semantic: semantic_paper(),
            on_accent: c(255, 255, 255, 1.0),
            serif: false,
        }
    } else {
        Preset {
            id: SYSTEM_THEME,
            ..glass.clone()
        }
    };
    let font_op = preset
        .opacities
        .map_or(DEFAULT_FONT_OPACITY, |opacities| opacities[1]);
    let text = Rgba::new(preset.font[0], preset.font[1], preset.font[2], font_op);
    let tint = Rgba::new(preset.tint[0], preset.tint[1], preset.tint[2], 1.0);
    let floor = |accent: Rgba| {
        glass_floor(
            tint,
            preset.control,
            [text, opaque(preset.secondary), opaque(preset.muted)],
            preset.selection,
            accent,
            accent,
            false,
        )
    };
    // What the glass needs with no accent cost at all: the text colour as
    // the accent. The first Windows shade that needs no more wins; a dark
    // accent (navy, dark red) on dark glass gets none, so its palest shade is
    // lightened toward the text until it reads at that face, rather than the
    // glass thickening to 0.80 for it.
    let free = floor(opaque(text));
    let costs_nothing =
        |accent: Rgba| floor(accent).is_some_and(|need| free.is_none_or(|free| need <= free));
    let shades: Vec<Rgba> = look
        .accents
        .iter()
        .map(|&[r, g, b]| c(r, g, b, 1.0))
        .collect();
    let palest = *shades.last().expect("four shades");
    let lightened = (1..=10).map(|step| mix(opaque(text), palest, step as f32 / 10.0));
    if let Some(accent) = shades
        .iter()
        .copied()
        .chain(lightened)
        .find(|&accent| costs_nothing(accent))
    {
        preset.accent = accent;
        preset.on_accent = on_fill(accent);
    }
    preset
}

/// How `ui_bg_image` fills the window, the webview's `background-size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BgLayout {
    /// Natural size, centred.
    Center,
    /// Scaled to cover, edges cropped.
    #[default]
    Fill,
    /// Scaled to the window's exact size.
    Stretch,
    /// Natural size, tiled.
    Duplicate,
}

impl BgLayout {
    pub const ALL: [BgLayout; 4] = [
        BgLayout::Center,
        BgLayout::Fill,
        BgLayout::Stretch,
        BgLayout::Duplicate,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == value)
    }

    /// The config spelling.
    pub fn key(self) -> &'static str {
        match self {
            BgLayout::Center => "center",
            BgLayout::Fill => "fill",
            BgLayout::Stretch => "stretch",
            BgLayout::Duplicate => "duplicate",
        }
    }
}

#[derive(Clone)]
pub struct Theme {
    pub tint: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub panel_fill: Rgba,
    pub control_fill: Rgba,
    pub selection_fill: Rgba,
    /// The selection bar's colour: the accent, or the text colour where the
    /// accent would need a thicker face to read on the selected row.
    pub selection_mark: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub on_accent: Rgba,
    pub font_family: SharedString,
    pub mono_family: SharedString,
    pub font_size: f32,
    pub border_thickness: f32,
    pub radius_scale: f32,
    pub inner_gap: f32,
    /// `layout`, or Ctrl+Shift+C's choice for this run.
    /// `ui_bg_image`: a picture under the cards, above the tint.
    pub bg_image: Option<PathBuf>,
    pub bg_layout: BgLayout,
    pub bg_opacity: f32,
    /// In pixels, the webview's `filter: blur()`.
    pub bg_blur: f32,
    /// `ui_compositor_blur`: whether the frost behind the window is wanted.
    pub compositor_blur: bool,
    /// Frost behind the cards, the compositor's or the background picture's.
    /// The tint's alpha is then the whole face's, control fill included.
    pub glass: bool,
    /// Blur Opacity in effect: the config's, else this theme's
    /// [`DEFAULT_BLUR_OPACITY`] raised until its text reads.
    pub blur_opacity: f32,
    /// `animations_enabled`: off collapses every motion to its last frame.
    pub animations: bool,
    /// `hints_enabled`: the hint lines and the author link.
    pub hints: bool,
    /// `search_placeholder`: what the empty search field says.
    pub placeholder: SharedString,
}

/// The `ui_*` triplets a preset seeds the settings sliders with.
pub struct PresetColours {
    pub tint: [f32; 3],
    pub font: [f32; 3],
    pub border: [f32; 3],
    /// Tint, font and border opacity, for the presets that own theirs.
    pub opacities: Option<[f32; 3]>,
}

pub fn preset_colours(id: &str) -> PresetColours {
    let p = preset(id);
    PresetColours {
        tint: p.tint,
        font: p.font,
        border: p.border,
        opacities: p.opacities,
    }
}

/// Where an unset `ui_compositor_blur` lands.
pub fn compositor_blur_default() -> bool {
    true
}

/// The config as last read from the file. Read at start and when the user
/// asks (reload, Save Config, a fresh config), never on a summon, as macOS
/// keeps it.
static FILE: RwLock<Option<Arc<HashMap<String, String>>>> = RwLock::new(None);

pub(crate) fn read_entries() -> Arc<HashMap<String, String>> {
    Arc::new(clean(config::get_config().entries))
}

/// The file's lines as the theme reads them: a trailing `# note` cut as
/// macOS and the engine cut it, and `key=` meaning unset, not "".
fn clean(entries: Vec<config::ConfigEntry>) -> HashMap<String, String> {
    entries
        .into_iter()
        .filter_map(|e| {
            let value = config::strip_inline_comment(&e.value).trim();
            (!value.is_empty()).then(|| (e.key, value.to_string()))
        })
        .collect()
}

/// The config as last loaded, without touching the file.
pub fn entries() -> Arc<HashMap<String, String>> {
    if let Some(file) = FILE.read().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return Arc::clone(file);
    }
    let mut guard = FILE.write().unwrap_or_else(|p| p.into_inner());
    Arc::clone(guard.get_or_insert_with(read_entries))
}

impl Theme {
    /// Resolve every token from the config as last loaded.
    pub fn from_config() -> Self {
        Self::from_entries(&entries())
    }

    /// Resolve every token from a key set: the file's, or the settings
    /// screen's working copy while a slider moves.
    pub fn from_entries(entries: &HashMap<String, String>) -> Self {
        let get = |key: &str| entries.get(key).map(String::as_str);
        let num =
            |key: &str, fallback: f32| get(key).and_then(|v| v.parse().ok()).unwrap_or(fallback);

        let id = get("ui_theme").unwrap_or(DEFAULT_THEME);
        let preset = preset(id);
        let [tint_op, font_op, border_op] = preset.opacities.unwrap_or([
            DEFAULT_TINT_OPACITY,
            DEFAULT_FONT_OPACITY,
            DEFAULT_BORDER_OPACITY,
        ]);
        // The preset is the base and the keys win over it, as the macOS
        // store reads the file: a tuned preset keeps its name and palette.
        let triplet = |prefix: &str, fallback: [f32; 3]| {
            [
                num(&format!("{prefix}_red"), fallback[0]),
                num(&format!("{prefix}_green"), fallback[1]),
                num(&format!("{prefix}_blue"), fallback[2]),
            ]
        };
        let rgba = |[r, g, b]: [f32; 3], a: f32| Rgba::new(r, g, b, a);
        let compositor_blur = match get(COMPOSITOR_BLUR_KEY) {
            Some(set) => set != "false",
            None => compositor_blur_default(),
        };
        let frost = get(BG_IMAGE_KEY).is_some() || (compositor_blur && crate::blur::can_frost());

        let font_family: SharedString = match get("ui_font_name").filter(|f| *f != SYSTEM_FONT) {
            Some(family) => family.to_string().into(),
            None if preset.serif => KINDLE_FONT.into(),
            None => PLATFORM_MONO.into(),
        };
        let text = rgba(
            triplet("ui_font", preset.font),
            num("ui_font_opacity", font_op),
        );
        // Custom has no palette of its own; the fallback preset only lends
        // its triplets to keys the config lacks.
        let (tint_fallback, border_fallback) = (preset.tint, preset.border);
        let preset = if id == CUSTOM_THEME {
            custom_preset(text)
        } else {
            preset.into_owned()
        };
        // On glass the faint tones are drawn at full strength: whatever
        // shows through the card already takes contrast from them.
        let (secondary, muted) = if frost {
            (opaque(preset.secondary), opaque(preset.muted))
        } else {
            (preset.secondary, preset.muted)
        };
        let tint_rgb = rgba(triplet("ui_tint", tint_fallback), 1.0);
        let tint_opacity = num("ui_tint_opacity", tint_op);
        // The selection bar is drawn in the accent unless the accent would
        // need a thicker face to read on the selected row than the text
        // colour does (Rosé Pine, Dracula, Kanagawa): then the bar takes the
        // text colour and the glass stays thinner.
        // The Acrylic recipe is on the compositor's frost only; a background
        // picture is drawn by Talaria with no luminosity layer.
        let acrylic = frost
            && get(BG_IMAGE_KEY).is_none()
            && compositor_blur
            && crate::blur::can_frost()
            && crate::blur::acrylic();
        let floor_with = |mark| {
            glass_floor(
                tint_rgb,
                preset.control,
                [text, secondary, muted],
                preset.selection,
                preset.accent,
                mark,
                acrylic,
            )
        };
        let (selection_mark, floor) = match (floor_with(preset.accent), floor_with(text)) {
            (Some(accent), Some(plain)) if plain < accent => (text, Some(plain)),
            (Some(accent), _) => (preset.accent, Some(accent)),
            (None, plain) => (text, plain),
        };
        let default_blur_opacity = floor.map_or(1.0, |floor| {
            if tint_opacity <= 0.0 {
                return DEFAULT_BLUR_OPACITY;
            }
            (floor / tint_opacity).clamp(DEFAULT_BLUR_OPACITY, 1.0)
        });
        let blur_opacity = get(BLUR_OPACITY_KEY)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| (v - OLD_DEFAULT_BLUR_OPACITY).abs() > 0.001)
            .map(|v| {
                if get(BLUR_STYLE_KEY).is_some_and(|style| RETIRED_BLUR_STYLES.contains(&style)) {
                    v.max(default_blur_opacity)
                } else {
                    v
                }
            })
            .unwrap_or(default_blur_opacity);

        Self {
            // Blur Opacity thins the tint only where there is frost to show
            // through it, the compositor's or the background picture's;
            // otherwise Tint Opacity alone decides, as the webview settled.
            tint: veil(
                tint_rgb,
                tint_opacity * if frost { blur_opacity } else { 1.0 },
            ),
            text,
            text_secondary: secondary,
            text_muted: muted,
            panel_fill: preset.panel,
            control_fill: preset.control,
            selection_fill: preset.selection,
            selection_mark,
            border: rgba(
                triplet("ui_border", border_fallback),
                num("ui_border_opacity", border_op),
            ),
            accent: preset.accent,
            success: preset.semantic[0],
            warning: preset.semantic[1],
            danger: preset.semantic[2],
            on_accent: preset.on_accent,
            font_family,
            mono_family: PLATFORM_MONO.into(),
            font_size: num("ui_font_size", FONT_SIZE_DEFAULT),
            border_thickness: num("ui_border_thickness", DEFAULT_BORDER_THICKNESS),
            radius_scale: num("ui_surface_radius", DEFAULT_RADIUS_SCALE),
            inner_gap: num("inner_gap", DEFAULT_INNER_GAP),
            bg_image: get(BG_IMAGE_KEY).map(PathBuf::from),
            bg_layout: get(BG_LAYOUT_KEY)
                .and_then(BgLayout::parse)
                .unwrap_or_default(),
            bg_opacity: num(BG_OPACITY_KEY, DEFAULT_BG_OPACITY),
            bg_blur: num(BG_BLUR_KEY, DEFAULT_BG_BLUR),
            compositor_blur,
            glass: frost,
            blur_opacity,
            animations: get(ANIMATIONS_KEY) != Some("false"),
            hints: get(HINTS_KEY) != Some("false"),
            placeholder: get(PLACEHOLDER_KEY).unwrap_or_default().to_string().into(),
        }
    }

    /// The tint's colour without its alpha, the flood the Acrylic recipe
    /// tones the backdrop toward.
    pub fn tint_rgb(&self) -> [f32; 3] {
        [
            self.tint.color.red,
            self.tint.color.green,
            self.tint.color.blue,
        ]
    }

    /// Frost actually behind the window: granted by the compositor and
    /// wanted by the user.
    pub fn frosted(&self) -> bool {
        self.compositor_blur && crate::blur::can_frost()
    }

    /// Gap above zero floats the search bar and results. At zero search uses
    /// the classic framed panel with hairline dividers.
    pub fn floating(&self) -> bool {
        self.inner_gap > 0.0
    }

    /// The classic panel's hairline (`--divider-color`): the selection
    /// colour, fainter.
    /// The hairline under a result row.
    pub fn row_divider(&self) -> Rgba {
        let divider = self.divider();
        veil(divider, divider.alpha * ROW_DIVIDER_OPACITY)
    }

    /// A key chip in the shortcuts list.
    pub fn key_fill(&self) -> Rgba {
        veil(self.text, KEY_FILL_ALPHA)
    }

    /// Selected text in the search field.
    pub fn text_selection(&self) -> Rgba {
        veil(self.accent, TEXT_SELECTION_ALPHA)
    }

    pub fn divider(&self) -> Rgba {
        let c = self.selection_fill;
        Rgba::new(c.color.red, c.color.green, c.color.blue, DIVIDER_ALPHA)
    }

    pub fn frame_size(&self) -> Size<Pixels> {
        size(px(window_w()), px(window_h()))
    }

    pub fn tile_radius(&self) -> f32 {
        TILE_RADIUS_BASE * self.radius_scale
    }
    pub fn bar_radius(&self) -> f32 {
        BAR_RADIUS_BASE * self.radius_scale
    }
    pub fn control_radius(&self) -> f32 {
        CONTROL_RADIUS_BASE * self.radius_scale
    }
    pub fn chip_radius(&self) -> f32 {
        CHIP_RADIUS_BASE * self.radius_scale
    }
    /// The tile behind a user-declared row's icon, in the list and in the
    /// preview header: the accent as its fill and as a one pixel ring.
    pub fn declared<E: Styled>(&self, tile: E) -> E {
        tile.bg(self.declared_fill())
            .border_1()
            .border_color(self.declared_ring())
    }
    pub fn declared_fill(&self) -> Rgba {
        veil(self.accent, DECLARED_FILL_ALPHA)
    }
    pub fn declared_ring(&self) -> Rgba {
        veil(self.accent, DECLARED_RING_ALPHA)
    }

    /// A layer inside a surface's border: its corner is that much tighter,
    /// or the corner shows a gap.
    pub fn inner_radius(&self, radius: f32) -> f32 {
        (radius - self.border_thickness).max(0.0)
    }

    /// The top bar and results card: control fill over the tint (`.pane-tile`).
    /// On glass the tint's alpha is the whole face's, so the tint under the
    /// control fill thins until the two add up to it, and a card shows as
    /// much of the frost as the framed panel does.
    pub fn card_face(&self) -> Rgba {
        if !self.glass {
            return over(self.control_fill, self.tint);
        }
        let under = veil(
            self.tint,
            face_share(self.tint.alpha, self.control_fill.alpha),
        );
        over(self.control_fill, under)
    }

    /// The face's colour is light, so the edge takes dark ink.
    fn light_face(&self) -> bool {
        luminance(self.tint) > 0.5
    }

    /// A card's shadows: the glass edge inside it, and a drop shadow under
    /// it. The drop shadow is off under a compositor blur: any shadow pixel
    /// in a gap would be frosted with it (shadow or blur, not both).
    pub fn card_shadow(&self) -> Vec<BoxShadow> {
        let mut shadows = self.glass_edge();
        if !self.frosted() {
            shadows.push(BoxShadow {
                color: hsla(0.0, 0.0, 0.0, SHADOW_ALPHA).into(),
                offset: point(px(0.0), px(SHADOW_OFFSET_Y)),
                blur_radius: px(SHADOW_BLUR),
                spread_radius: px(0.0),
                inset: false,
            });
        }
        shadows
    }

    /// The top highlight, as inset shadows. The line reaches one pixel past
    /// the border, since the border is painted over it. On a light face the
    /// line is dark, since a white one disappears into a pale card.
    pub fn glass_edge(&self) -> Vec<BoxShadow> {
        let white = |alpha: f32| hsla(0.0, 0.0, 1.0, alpha);
        let (top_line, top_glow) = if self.light_face() {
            (
                hsla(0.0, 0.0, 0.0, TOP_LINE_ALPHA_ON_LIGHT),
                white(TOP_GLOW_ALPHA_ON_LIGHT),
            )
        } else {
            (white(TOP_LINE_ALPHA), white(TOP_GLOW_ALPHA))
        };
        vec![
            BoxShadow::new(px(0.0), px(self.border_thickness + 1.0), top_line).inset(),
            BoxShadow::new(px(0.0), px(TOP_GLOW_OFFSET_Y), top_glow)
                .blur_radius(px(TOP_GLOW_BLUR))
                .inset(),
        ]
    }
}

static THEME: RwLock<Option<Arc<Theme>>> = RwLock::new(None);
/// Centred, its top on the window's.
pub fn place_frame(frame: Size<Pixels>, viewport: Size<Pixels>) -> Bounds<Pixels> {
    let x = (f32::from(viewport.width - frame.width) / 2.0).round();
    Bounds::new(point(px(x), px(0.0)), frame)
}

/// Read the file again and resolve from it: at start, and when the user
/// asks. A summon reuses what this read.
pub fn load() {
    let entries = read_entries();
    let theme = Theme::from_entries(&entries);
    *FILE.write().unwrap_or_else(|p| p.into_inner()) = Some(entries);
    install(theme);
}

/// Make `theme` the one every render reads, written to the config or not.
pub fn install(theme: Theme) {
    *THEME.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(theme));
}

/// A snapshot for one render, so every token in a frame agrees. A refcount
/// bump, not a copy: renders and key handlers take one per call.
pub fn get() -> Arc<Theme> {
    let guard = THEME.read().unwrap_or_else(|p| p.into_inner());
    match guard.as_ref() {
        Some(theme) => Arc::clone(theme),
        None => Arc::new(Theme::from_config()),
    }
}

/// `c` with no transparency: a popover over content.
pub fn opaque(c: Rgba) -> Rgba {
    Rgba::new(c.color.red, c.color.green, c.color.blue, 1.0)
}

pub fn hsla_of(c: Rgba) -> Hsla {
    c.into_color()
}

/// `tint` at `alpha` laid over `face`: the accent wash of an active tile, the
/// danger wash of an armed one. Still one quad.
pub fn wash(face: Rgba, tint: Rgba, alpha: f32) -> Rgba {
    over(veil(tint, alpha), face)
}

/// `colour` at `alpha`: what a wash lays over a face, as a layer of its own.
pub fn veil(colour: Rgba, alpha: f32) -> Rgba {
    Rgba::new(
        colour.color.red,
        colour.color.green,
        colour.color.blue,
        alpha,
    )
}

/// `color-mix(in srgb, a <share>, b)`: the hover and state borders.
pub fn mix(a: Rgba, b: Rgba, share: f32) -> Rgba {
    let lerp = |x: f32, y: f32| x * share + y * (1.0 - share);
    Rgba::new(
        lerp(a.color.red, b.color.red),
        lerp(a.color.green, b.color.green),
        lerp(a.color.blue, b.color.blue),
        lerp(a.alpha, b.alpha),
    )
}

/// The tint's alpha under a control fill of `control` so the two together
/// cover `face`: 1 - (1 - face) / (1 - control), none if the fill alone
/// already covers that much.
fn face_share(face: f32, control: f32) -> f32 {
    if control >= 1.0 {
        return 0.0;
    }
    (1.0 - (1.0 - face) / (1.0 - control)).clamp(0.0, 1.0)
}

/// WCAG relative luminance of an opaque sRGB colour.
fn relative_luminance(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.color.red) + 0.7152 * lin(c.color.green) + 0.0722 * lin(c.color.blue)
}

/// WCAG contrast ratio of two opaque colours, 1 to 21.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The least whole-face alpha, in hundredths, at which a card of this tint
/// and control fill keeps `[text, secondary, faint]` readable over the
/// worst desktop: white behind a dark tint, black behind a light one. The
/// selected row's title counts as text, its context line (drawn in the
/// secondary tone there) as faint text, and the accent and the selection
/// bar's `mark` as graphics. None when even a solid card falls short; the
/// colours are then the user's. With `acrylic` the desktop is the one the
/// Acrylic recipe hands the face: see [`worst_desktop`].
fn glass_floor(
    tint: Rgba,
    control: Rgba,
    [text, secondary, faint]: [Rgba; 3],
    selection: Rgba,
    accent: Rgba,
    mark: Rgba,
    acrylic: bool,
) -> Option<f32> {
    let desktop = worst_desktop(tint, acrylic);
    (0..=100).map(|i| i as f32 / 100.0).find(|&face| {
        let card = over(control, veil(tint, face_share(face, control.alpha)));
        let seen = over(card, desktop);
        let reads = |ink: Rgba, need: f32| contrast(over(ink, seen), seen) >= need;
        let selected = over(selection, seen);
        let reads_selected = |ink: Rgba, need: f32| contrast(over(ink, selected), selected) >= need;
        reads(text, GLASS_TEXT_CONTRAST)
            && reads(secondary, GLASS_TEXT_CONTRAST)
            && reads(faint, GLASS_FAINT_CONTRAST)
            && reads(accent, GLASS_ACCENT_CONTRAST)
            && reads_selected(text, GLASS_TEXT_CONTRAST)
            && reads_selected(secondary, GLASS_FAINT_CONTRAST)
            && reads_selected(mark, GLASS_ACCENT_CONTRAST)
    })
}

/// The desktop that leaves the least contrast behind a card of this tint:
/// white behind a dark tint, black behind a light one. Under the Acrylic
/// recipe the luminosity layer has already given it
/// [`crate::blur::ACRYLIC_LUMINOSITY`] of the tint's brightness, so white
/// behind dark glass reaches the face as a grey and the face can be thinner.
/// The mix is taken in gamma and in linear light, whichever leaves less
/// contrast, with the grain at its brightest (or darkest) on top.
fn worst_desktop(tint: Rgba, acrylic: bool) -> Rgba {
    let light_tint = luminance(tint) > 0.5;
    let pole = if light_tint { 0.0 } else { 1.0 };
    let level = if acrylic {
        let share = crate::blur::ACRYLIC_LUMINOSITY;
        let grain = crate::blur::ACRYLIC_NOISE;
        let y = luminance(tint);
        let gamma = pole + (y - pole) * share;
        let linear = to_srgb(to_linear(pole) + (to_linear(y) - to_linear(pole)) * share);
        if light_tint {
            gamma.min(linear) * (1.0 - grain)
        } else {
            let v = gamma.max(linear);
            v + (1.0 - v) * grain
        }
    } else {
        pole
    };
    Rgba::new(level, level, level, 1.0)
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Source-over, what the CSS gradient stacks resolve to on a transparent
/// window. One flat colour per face keeps it a single quad.
fn over(top: Rgba, bottom: Rgba) -> Rgba {
    let alpha = top.alpha + bottom.alpha * (1.0 - top.alpha);
    if alpha == 0.0 {
        return Rgba::new(0.0, 0.0, 0.0, 0.0);
    }
    let mix = |t: f32, b: f32| (t * top.alpha + b * bottom.alpha * (1.0 - top.alpha)) / alpha;
    Rgba::new(
        mix(top.color.red, bottom.color.red),
        mix(top.color.green, bottom.color.green),
        mix(top.color.blue, bottom.color.blue),
        alpha,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_scales_with_the_screen() {
        assert_eq!(scaled_size(1080.0), (680.0, 440.0));
        assert_eq!(scaled_size(1440.0), (816.0, 528.0));
        assert_eq!(scaled_size(1920.0), (884.0, 572.0));
    }

    fn theme(pairs: &[(&str, &str)]) -> Theme {
        let entries = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Theme::from_entries(&entries)
    }

    #[test]
    fn the_body_text_is_the_bundled_mono_unless_a_font_is_named() {
        assert_eq!(theme(&[]).font_family.as_ref(), PLATFORM_MONO);
        assert_eq!(
            theme(&[("ui_font_name", SYSTEM_FONT)]).font_family.as_ref(),
            PLATFORM_MONO
        );
        assert_eq!(
            theme(&[("ui_font_name", "Inter")]).font_family.as_ref(),
            "Inter"
        );
    }

    #[test]
    fn hints_stay_on_unless_turned_off() {
        assert!(theme(&[]).hints);
        assert!(theme(&[(HINTS_KEY, "true")]).hints);
        assert!(!theme(&[(HINTS_KEY, "false")]).hints);
    }

    #[test]
    fn the_placeholder_is_the_config_text_with_no_fallback() {
        assert_eq!(theme(&[]).placeholder.as_ref(), "");
        assert_eq!(
            theme(&[(PLACEHOLDER_KEY, "Type whatever you want")])
                .placeholder
                .as_ref(),
            "Type whatever you want"
        );
    }

    /// Frost from a background picture: the same glass as the compositor's,
    /// and the one a test can turn on.
    fn glass(pairs: &[(&str, &str)]) -> Theme {
        let mut pairs = pairs.to_vec();
        pairs.push((BG_IMAGE_KEY, "C:/pics/wall.png"));
        theme(&pairs)
    }

    const PRESET_IDS: [&str; 9] = [
        "glass",
        "catppuccin",
        "tokyo-night",
        "rose-pine",
        "gruvbox",
        "dracula",
        "kanagawa",
        "kindle",
        "liquid",
    ];

    #[test]
    fn every_preset_names_a_real_preset() {
        let ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
        assert_eq!(ids, PRESET_IDS);
    }

    #[test]
    fn the_default_glass_keeps_every_preset_readable_on_any_desktop() {
        for id in PRESET_IDS {
            let th = glass(&[("ui_theme", id)]);
            let face = th.card_face();
            assert!(
                (0.55..=0.9).contains(&face.alpha),
                "{id}: the card face is {:.2}",
                face.alpha
            );
            let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
            let black = Rgba::new(0.0, 0.0, 0.0, 1.0);
            for desktop in [white, black] {
                let seen = over(face, desktop);
                let ratio = |ink: Rgba| contrast(over(ink, seen), seen);
                assert!(ratio(th.text) >= 4.49, "{id}: text {:.2}", ratio(th.text));
                assert!(
                    ratio(th.text_secondary) >= 4.49,
                    "{id}: secondary {:.2}",
                    ratio(th.text_secondary)
                );
                assert!(
                    ratio(th.text_muted) >= 2.99,
                    "{id}: faint {:.2}",
                    ratio(th.text_muted)
                );
            }
        }
    }

    #[test]
    fn on_glass_the_card_and_the_panel_show_the_same_tint() {
        for id in PRESET_IDS {
            let th = glass(&[("ui_theme", id)]);
            assert!(
                (th.card_face().alpha - th.tint.alpha).abs() < 1e-4,
                "{id}: card {:.3}, panel {:.3}",
                th.card_face().alpha,
                th.tint.alpha
            );
        }
    }

    #[test]
    fn the_default_glass_is_the_thinnest_that_reads() {
        let th = glass(&[]);
        let face = th.card_face().alpha;
        assert!(
            (0.55..=0.7).contains(&face),
            "the default face is {face:.2}"
        );
        for id in PRESET_IDS {
            assert!(
                glass(&[("ui_theme", id)]).card_face().alpha >= face - 1e-4,
                "{id}"
            );
        }
    }

    #[test]
    fn the_default_frame_is_a_one_pixel_hairline() {
        let th = theme(&[]);
        assert_eq!(th.border_thickness, 1.0);
        assert_eq!(th.border.alpha, DEFAULT_BORDER_OPACITY);
    }

    /// Over a white desktop, the worst for a dark theme: the selected row's
    /// title, the accent and the selection itself stay readable.
    #[test]
    fn the_default_selection_and_accent_read_over_white() {
        let th = glass(&[]);
        let seen = over(th.card_face(), Rgba::new(1.0, 1.0, 1.0, 1.0));
        let selected = over(th.selection_fill, seen);
        assert!((0.12..=0.14).contains(&th.selection_fill.alpha));
        assert!(contrast(over(th.text, selected), selected) >= GLASS_TEXT_CONTRAST);
        assert!(contrast(over(th.accent, seen), seen) >= GLASS_ACCENT_CONTRAST);
        assert!(contrast(over(th.accent, selected), selected) >= GLASS_ACCENT_CONTRAST);
    }

    /// The selected row's context line and its bar, over the worst desktop
    /// at each theme's own default face.
    #[test]
    fn every_preset_keeps_its_selected_row_readable() {
        for id in PRESET_IDS {
            let th = glass(&[("ui_theme", id)]);
            let desktop = if luminance(th.tint) > 0.5 {
                Rgba::new(0.0, 0.0, 0.0, 1.0)
            } else {
                Rgba::new(1.0, 1.0, 1.0, 1.0)
            };
            let seen = over(th.card_face(), desktop);
            let selected = over(th.selection_fill, seen);
            let ratio = |ink: Rgba| contrast(over(ink, selected), selected);
            // A hair under the targets, for rounding between the floor and
            // the face it sets.
            assert!(ratio(th.text) >= 4.49, "{id}: title {:.2}", ratio(th.text));
            assert!(
                ratio(th.text_secondary) >= 2.99,
                "{id}: path {:.2}",
                ratio(th.text_secondary)
            );
            assert!(
                ratio(th.selection_mark) >= 2.99,
                "{id}: bar {:.2}",
                ratio(th.selection_mark)
            );
        }
        assert_eq!(glass(&[]).selection_mark, glass(&[]).accent);
        for id in ["rose-pine", "dracula", "kanagawa"] {
            let th = glass(&[("ui_theme", id)]);
            assert_eq!(th.selection_mark, th.text, "{id}");
        }
    }

    #[test]
    fn every_preset_still_has_a_readable_floor() {
        for id in PRESET_IDS {
            let preset = preset(id);
            // The text as the app draws it, at the preset's own opacity.
            let font_op = preset.opacities.map_or(DEFAULT_FONT_OPACITY, |o| o[1]);
            let text = Rgba::new(preset.font[0], preset.font[1], preset.font[2], font_op);
            let floor_with = |mark| {
                glass_floor(
                    Rgba::new(preset.tint[0], preset.tint[1], preset.tint[2], 1.0),
                    preset.control,
                    [text, opaque(preset.secondary), opaque(preset.muted)],
                    preset.selection,
                    preset.accent,
                    mark,
                    false,
                )
            };
            assert!(
                floor_with(preset.accent)
                    .or_else(|| floor_with(text))
                    .is_some(),
                "{id}"
            );
        }
    }

    const BLUE_DARK: SystemLook = SystemLook {
        light: false,
        accents: [
            [0, 120, 212],
            [66, 156, 227],
            [118, 185, 237],
            [166, 216, 255],
        ],
    };
    const BLUE_LIGHT: SystemLook = SystemLook {
        light: true,
        accents: [[0, 120, 212], [0, 90, 158], [0, 66, 117], [0, 38, 66]],
    };
    /// No shade of it reads on light glass at any face.
    const YELLOW_LIGHT: SystemLook = SystemLook {
        light: true,
        accents: [[255, 255, 0]; 4],
    };

    /// Navy on dark glass: every Windows shade of it would thicken the face,
    /// so the palest is lightened until it costs nothing.
    #[test]
    fn a_dark_windows_accent_is_lightened_not_paid_for_in_face() {
        let navy = SystemLook {
            light: false,
            accents: [[0, 0, 128], [16, 16, 140], [28, 28, 160], [40, 40, 180]],
        };
        let preset = system_preset(Some(navy));
        let shades: Vec<Rgba> = navy
            .accents
            .iter()
            .map(|&[r, g, b]| c(r, g, b, 1.0))
            .collect();
        assert!(!shades.contains(&preset.accent), "{:?}", preset.accent);
        let text = Rgba::new(1.0, 1.0, 1.0, 1.0);
        let floor = |accent| {
            glass_floor(
                Rgba::new(preset.tint[0], preset.tint[1], preset.tint[2], 1.0),
                preset.control,
                [text, opaque(preset.secondary), opaque(preset.muted)],
                preset.selection,
                accent,
                accent,
                false,
            )
        };
        assert_eq!(floor(preset.accent), floor(text));
        *SYSTEM_LOOK.write().unwrap() = Some(navy);
        assert!(glass(&[("ui_theme", SYSTEM_THEME)]).card_face().alpha <= 0.7);
    }

    /// The Acrylic layer turns white behind dark glass into a grey, so Glass
    /// can thin out to the clamp; black behind light glass lifts the same way.
    #[test]
    fn under_acrylic_the_glass_is_sized_for_the_toned_desktop() {
        let dark = worst_desktop(Rgba::new(0.06, 0.06, 0.07, 1.0), true);
        assert!((0.5..0.8).contains(&dark.color.red), "{:?}", dark);
        let light = worst_desktop(Rgba::new(0.96, 0.96, 0.97, 1.0), true);
        assert!((0.3..0.6).contains(&light.color.red), "{:?}", light);
        let glass = preset(DEFAULT_THEME);
        let text = Rgba::new(1.0, 1.0, 1.0, 1.0);
        let floor = |acrylic| {
            glass_floor(
                Rgba::new(glass.tint[0], glass.tint[1], glass.tint[2], 1.0),
                glass.control,
                [text, opaque(glass.secondary), opaque(glass.muted)],
                glass.selection,
                glass.accent,
                glass.accent,
                acrylic,
            )
            .expect("Glass has a floor")
        };
        assert!(floor(true) < floor(false));
        assert!(
            floor(true) <= DEFAULT_TINT_OPACITY * DEFAULT_BLUR_OPACITY,
            "{}",
            floor(true)
        );
    }

    #[test]
    fn the_system_theme_takes_the_windows_shade_that_reads_soonest() {
        let dark = system_preset(Some(BLUE_DARK));
        assert_eq!(dark.accent, c(166, 216, 255, 1.0));
        assert_eq!(dark.tint, preset(DEFAULT_THEME).tint);
        let light = system_preset(Some(BLUE_LIGHT));
        // Dark1 still costs a hundredth of face; Dark2 is the first that
        // costs nothing.
        assert_eq!(light.accent, c(0, 66, 117, 1.0));
        assert!(luminance(Rgba::new(light.tint[0], light.tint[1], light.tint[2], 1.0)) > 0.5);
        assert_eq!(light.border, [0.0; 3]);
        let yellow = system_preset(Some(YELLOW_LIGHT));
        let (r, g, b) = SYSTEM_LIGHT_ACCENT;
        assert_eq!(yellow.accent, c(r, g, b, 1.0));
        assert_eq!(system_preset(None).accent, preset(DEFAULT_THEME).accent);
    }

    /// The whole System theme, light and dark, over the worst desktop for
    /// each: the face stays glass and every tone and the selected row read.
    #[test]
    fn the_system_theme_reads_in_light_and_dark() {
        for look in [BLUE_DARK, BLUE_LIGHT, YELLOW_LIGHT] {
            *SYSTEM_LOOK.write().unwrap() = Some(look);
            let th = glass(&[("ui_theme", SYSTEM_THEME)]);
            assert_eq!(luminance(th.tint) > 0.5, look.light);
            let face = th.card_face();
            assert!(
                (0.55..=0.9).contains(&face.alpha),
                "{look:?}: {:.2}",
                face.alpha
            );
            let desktop = if look.light {
                Rgba::new(0.0, 0.0, 0.0, 1.0)
            } else {
                Rgba::new(1.0, 1.0, 1.0, 1.0)
            };
            let seen = over(face, desktop);
            let selected = over(th.selection_fill, seen);
            let on = |ink: Rgba, under: Rgba| contrast(over(ink, under), under);
            assert!(on(th.text, seen) >= 4.49, "{look:?}");
            assert!(on(th.text_secondary, seen) >= 4.49, "{look:?}");
            assert!(on(th.text_muted, seen) >= 2.99, "{look:?}");
            assert!(on(th.accent, seen) >= 2.99, "{look:?}");
            assert!(on(th.text, selected) >= 4.49, "{look:?}");
            assert!(on(th.selection_mark, selected) >= 2.99, "{look:?}");
        }
    }

    /// Catppuccin and Gruvbox thin out with their brighter tones, and every
    /// selected row stands apart from the rows beside it over a white
    /// desktop (Catppuccin's sat at 1.07:1; it now clears Glass's 1.3).
    #[test]
    fn every_dark_preset_selection_stands_out_and_catppuccin_and_gruvbox_thinned() {
        for (id, most) in [("catppuccin", 0.8), ("gruvbox", 0.8)] {
            let face = glass(&[("ui_theme", id)]).card_face().alpha;
            assert!(face <= most, "{id}: {face:.2}");
        }
        for id in PRESET_IDS {
            let th = glass(&[("ui_theme", id)]);
            if luminance(th.tint) > 0.5 {
                continue;
            }
            let seen = over(th.card_face(), Rgba::new(1.0, 1.0, 1.0, 1.0));
            let selected = over(th.selection_fill, seen);
            let need = if id == "catppuccin" { 1.3 } else { 1.15 };
            assert!(
                contrast(selected, seen) >= need,
                "{id}: {:.2}",
                contrast(selected, seen)
            );
        }
    }

    #[test]
    fn a_chosen_blur_opacity_sets_the_whole_face() {
        let th = glass(&[("ui_theme", "kanagawa"), (BLUR_OPACITY_KEY, "0.7")]);
        assert!((th.card_face().alpha - DEFAULT_TINT_OPACITY * 0.7).abs() < 1e-4);
        assert!((0.55..=0.7).contains(&th.card_face().alpha));
        let liquid = glass(&[("ui_theme", "liquid"), (BLUR_OPACITY_KEY, "0.8")]);
        assert!((0.55..=0.7).contains(&liquid.card_face().alpha));
    }

    #[test]
    fn an_old_acrylic_style_is_raised_to_the_readable_floor() {
        let floor = glass(&[]).blur_opacity;
        for style in RETIRED_BLUR_STYLES {
            let th = glass(&[(BLUR_STYLE_KEY, style), (BLUR_OPACITY_KEY, "0.35")]);
            assert_eq!(th.blur_opacity, floor, "{style}");
        }
        // A value moved on the slider is still the user's.
        let chosen = glass(&[(BLUR_OPACITY_KEY, "0.35")]);
        assert_eq!(chosen.blur_opacity, 0.35);
    }

    #[test]
    fn a_saved_old_default_reads_as_unset() {
        let saved = glass(&[(BLUR_OPACITY_KEY, "0.95")]);
        let unset = glass(&[]);
        assert_eq!(saved.blur_opacity, unset.blur_opacity);
        assert_eq!(saved.tint.alpha, unset.tint.alpha);
        assert!(unset.blur_opacity >= DEFAULT_BLUR_OPACITY);
    }

    #[test]
    fn without_glass_the_tint_and_faint_text_keep_their_preset_alpha() {
        let th = theme(&[("ui_theme", "kanagawa"), (COMPOSITOR_BLUR_KEY, "false")]);
        assert!(!th.glass);
        assert_eq!(th.tint.alpha, DEFAULT_TINT_OPACITY);
        assert!(th.text_muted.alpha < 1.0);
        assert_eq!(glass(&[("ui_theme", "kanagawa")]).text_muted.alpha, 1.0);
    }

    #[test]
    fn a_card_draws_its_glass_edge_inside_and_its_shadow_outside() {
        let th = theme(&[]);
        let shadows = th.card_shadow();
        assert!(shadows[..2].iter().all(|s| s.inset));
        let drops: Vec<_> = shadows.iter().filter(|s| !s.inset).collect();
        assert_eq!(drops.len(), if th.frosted() { 0 } else { 1 });
        assert_eq!(th.glass_edge().len(), 2);
    }

    #[test]
    fn a_light_face_takes_a_dark_top_line() {
        let line = |id: &str| glass(&[("ui_theme", id)]).glass_edge()[0].color;
        assert!(line("kindle") == hsla(0.0, 0.0, 0.0, TOP_LINE_ALPHA_ON_LIGHT).into());
        assert!(line("glass") == hsla(0.0, 0.0, 1.0, TOP_LINE_ALPHA).into());
    }

    #[test]
    fn a_trailing_comment_is_cut_from_every_value() {
        let entry = |key: &str, value: &str| config::ConfigEntry {
            key: key.to_string(),
            value: value.to_string(),
        };
        let read = clean(vec![
            entry(HINTS_KEY, "false # hide them"),
            entry(PLACEHOLDER_KEY, "Find it  # mine"),
            entry(BG_IMAGE_KEY, "/pics/a#1.png"),
            entry("layout", "# nothing yet"),
        ]);
        let get = |key: &str| read.get(key).map(String::as_str);
        assert_eq!(get(HINTS_KEY), Some("false"));
        assert_eq!(get(PLACEHOLDER_KEY), Some("Find it"));
        assert_eq!(get(BG_IMAGE_KEY), Some("/pics/a#1.png"));
        assert_eq!(get("layout"), None);
    }
}
