//! Colour palette and terminal colour-capability detection.

use std::sync::OnceLock;

use ratatui::style::{Color, Modifier};

/// Color capability of the attached terminal, detected conservatively from environment
/// variables (never assumed from `TERM` alone, never forced when unsupported).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
    Basic,
    /// `NO_COLOR` is set, or the terminal reports no color support at all.
    NoColor,
}

/// Reads `NO_COLOR`, `COLORTERM` and `TERM` to pick a rendering mode. `COLORTERM` is the
/// de-facto signal for truecolor support; `TERM` alone is only trusted for the common
/// `*256color*` and `dumb` cases, never assumed to imply truecolor.
pub fn detect_color_mode() -> ColorMode {
    if std::env::var_os("NO_COLOR").is_some() {
        return ColorMode::NoColor;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    if term == "dumb" || term.is_empty() {
        return ColorMode::NoColor;
    }
    let colorterm = std::env::var("COLORTERM")
        .unwrap_or_default()
        .to_lowercase();
    if colorterm.contains("truecolor") || colorterm.contains("24bit") {
        return ColorMode::TrueColor;
    }
    if term.contains("256color") {
        return ColorMode::Ansi256;
    }
    ColorMode::Basic
}

static MODE: OnceLock<ColorMode> = OnceLock::new();

/// The color mode selected for this run (detected once, on first use).
pub fn mode() -> ColorMode {
    *MODE.get_or_init(detect_color_mode)
}

/// Nearest xterm 256-color palette index for an RGB triple (6x6x6 cube plus the 24-step
/// greyscale ramp), used to downgrade the truecolor theme when truecolor isn't available.
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let level_index = |v: u8| -> usize {
        LEVELS
            .iter()
            .enumerate()
            .min_by_key(|&(_, &l)| (l - v as i32).abs())
            .map(|(i, _)| i)
            .unwrap()
    };
    let dist = |a: (i32, i32, i32), b: (i32, i32, i32)| {
        let (dr, dg, db) = (a.0 - b.0, a.1 - b.1, a.2 - b.2);
        dr * dr + dg * dg + db * db
    };
    let (ri, gi, bi) = (level_index(r), level_index(g), level_index(b));
    let cube_rgb = (LEVELS[ri], LEVELS[gi], LEVELS[bi]);
    let cube_index = 16 + 36 * ri + 6 * gi + bi;
    let cube_dist = dist(cube_rgb, (r as i32, g as i32, b as i32));

    let gray = (r as i32 + g as i32 + b as i32) / 3;
    let gray_step = (((gray - 8).max(0)) / 10).min(23);
    let gray_val = 8 + 10 * gray_step;
    let gray_index = 232 + gray_step;
    let gray_dist = dist(
        (gray_val, gray_val, gray_val),
        (r as i32, g as i32, b as i32),
    );

    if gray_dist < cube_dist {
        gray_index as u8
    } else {
        cube_index as u8
    }
}

fn downgrade(c: Color, mode: ColorMode) -> Color {
    match mode {
        ColorMode::TrueColor => c,
        ColorMode::Ansi256 => match c {
            Color::Rgb(r, g, b) => Color::Indexed(nearest_256(r, g, b)),
            other => other,
        },
        ColorMode::Basic | ColorMode::NoColor => c,
    }
}

/// Adapts a (truecolor) theme palette to the given rendering capability. Truecolor passes
/// through unchanged; 256-color maps every RGB value to its nearest palette index; basic
/// ANSI swaps in a restrained, high-contrast 16-color set that keeps semantic roles
/// distinguishable; no-color clears every role to the terminal default and leans on
/// [`highlight_mod`]/[`emphasis_style`] (modifiers, not colors) for emphasis.
pub fn adapt(p: Palette, mode: ColorMode) -> Palette {
    match mode {
        ColorMode::TrueColor => p,
        ColorMode::Ansi256 => Palette {
            background: downgrade(p.background, mode),
            surface: downgrade(p.surface, mode),
            surface_raised: downgrade(p.surface_raised, mode),
            border: downgrade(p.border, mode),
            text_primary: downgrade(p.text_primary, mode),
            muted: downgrade(p.muted, mode),
            accent: downgrade(p.accent, mode),
            rust: downgrade(p.rust, mode),
            ok: downgrade(p.ok, mode),
            warn: downgrade(p.warn, mode),
            err: downgrade(p.err, mode),
        },
        ColorMode::Basic => Palette {
            background: Color::Black,
            surface: Color::Black,
            surface_raised: Color::DarkGray,
            border: Color::DarkGray,
            text_primary: Color::White,
            muted: Color::Gray,
            accent: Color::Yellow,
            rust: Color::Red,
            ok: Color::Green,
            warn: Color::Yellow,
            err: Color::Red,
        },
        ColorMode::NoColor => Palette {
            background: Color::Reset,
            surface: Color::Reset,
            surface_raised: Color::Reset,
            border: Color::Reset,
            text_primary: Color::Reset,
            muted: Color::Reset,
            accent: Color::Reset,
            rust: Color::Reset,
            ok: Color::Reset,
            warn: Color::Reset,
            err: Color::Reset,
        },
    }
}

/// Modifier-based emphasis for rows/spans that would otherwise rely purely on a background
/// color change (selection highlights). In [`ColorMode::NoColor`] there is no background
/// color to lean on, so selection falls back to reverse video; other modes already get
/// enough contrast from color and add nothing extra here.
pub fn highlight_mod() -> Modifier {
    if mode() == ColorMode::NoColor {
        Modifier::REVERSED
    } else {
        Modifier::empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Base app background (graphite).
    pub background: Color,
    /// Sidebar / list / dialog background (deep surface).
    pub surface: Color,
    /// Selected rows and raised chrome (dark slate).
    pub surface_raised: Color,
    /// Borders and separators (soft border).
    pub border: Color,
    /// Main foreground text (warm light).
    pub text_primary: Color,
    /// Secondary / muted text (steel blue-gray).
    pub muted: Color,
    /// Primary accent (burnt orange) — focus, selection, headings.
    pub accent: Color,
    /// Secondary accent (rust red) — unsaved-change markers and separators.
    pub rust: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
}

impl Default for Palette {
    fn default() -> Self {
        Palette {
            background: Color::Rgb(0x17, 0x1B, 0x21),
            surface: Color::Rgb(0x22, 0x27, 0x2F),
            surface_raised: Color::Rgb(0x34, 0x3B, 0x46),
            border: Color::Rgb(0x48, 0x51, 0x5D),
            text_primary: Color::Rgb(0xE5, 0xE8, 0xEE),
            muted: Color::Rgb(0x8F, 0x9C, 0xAC),
            accent: Color::Rgb(0xD9, 0x78, 0x39),
            rust: Color::Rgb(0xA9, 0x4E, 0x3B),
            ok: Color::Rgb(0x79, 0xB8, 0x9B),
            warn: Color::Rgb(0xD5, 0xA1, 0x5F),
            err: Color::Rgb(0xD1, 0x7B, 0x70),
        }
    }
}

static PALETTE: OnceLock<Palette> = OnceLock::new();

/// Resolves the Industrial Forge palette down to what the terminal can render.
pub fn init() {
    let _ = PALETTE.set(adapt(Palette::default(), mode()));
}

fn get() -> &'static Palette {
    PALETTE.get_or_init(Palette::default)
}

pub fn background() -> Color {
    get().background
}
pub fn surface_raised() -> Color {
    get().surface_raised
}
pub fn border() -> Color {
    get().border
}
pub fn text_primary() -> Color {
    get().text_primary
}
pub fn muted() -> Color {
    get().muted
}
pub fn accent() -> Color {
    get().accent
}
pub fn rust() -> Color {
    get().rust
}
pub fn warn() -> Color {
    get().warn
}
pub fn err() -> Color {
    get().err
}
