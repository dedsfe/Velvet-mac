//! Colours. Terminal palette is a calm dark one; the chrome is black + glass.

use alacritty_terminal::vte::ansi::Rgb;
use gpui::{hsla, rgba, Hsla};

const fn c(hex: u32) -> Rgb {
    Rgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
}

const BG: Rgb = c(0x000000);
const FG: Rgb = c(0xE8E6E3);
const CURSOR: Rgb = c(0xE8C547);

const ANSI: [Rgb; 16] = [
    c(0x1C1C1E), c(0xFF6B6B), c(0x5FD38D), c(0xE8C547),
    c(0x6CA7FF), c(0xC792EA), c(0x5CCFE6), c(0xD6D6D6),
    c(0x5C5C60), c(0xFF8787), c(0x7EE2A8), c(0xF2D872),
    c(0x8DBBFF), c(0xD7AEF2), c(0x84DDEE), c(0xFFFFFF),
];

/// Paper (white background), like Terminal.app's Basic profile.
const PAPER_FG: Rgb = c(0x1D1D1F);
const PAPER_BG: Rgb = c(0xFFFFFF);
const PAPER_CURSOR: Rgb = c(0x3A3A3C);
const PAPER_ANSI: [Rgb; 16] = [
    c(0x1D1D1F), c(0xC4302B), c(0x1F8A3B), c(0x9A6A00),
    c(0x1F5FD1), c(0x8E3FB8), c(0x0F7F8F), c(0x8A8A8E),
    c(0x5C5C60), c(0xE0413B), c(0x27A148), c(0xB88200),
    c(0x3B7BEA), c(0xA858D1), c(0x1797A8), c(0x1D1D1F),
];

// ---------- background mode ----------

thread_local! {
    /// 0 black · 1 glass · 2 white · 3 photo.
    static MODE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// Set while the terminals' area (panes, their headers, the picture strip) is built:
    /// only that part sits on the chosen background; menus and the sidebar stay on dark glass.
    static CANVAS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn mode_of(name: &str) -> u8 {
    match name {
        "glass" => 1,
        "white" => 2,
        "photo" => 3,
        _ => 0,
    }
}

pub fn set_mode(m: u8) {
    MODE.with(|x| x.set(m));
}

pub fn mode() -> u8 {
    MODE.with(|x| x.get())
}

/// Builds something that sits on the background (not on the glass).
pub fn on_canvas<R>(f: impl FnOnce() -> R) -> R {
    let was = CANVAS.with(|c| c.replace(true));
    let r = f();
    CANVAS.with(|c| c.set(was));
    r
}

/// Dark ink on white: the white background, while the canvas is being built.
pub fn paper() -> bool {
    mode() == 2 && CANVAS.with(|c| c.get())
}

/// What a pane's header buttons sit on (they hide the end of the name).
pub fn canvas_fill() -> Hsla {
    match mode() {
        0 => hsla(0., 0., 0., 1.),
        2 => hsla(0., 0., 1., 1.),
        _ => hsla(0., 0., 0., 0.),
    }
}

/// White light on dark, black shade on paper.
pub fn wash(a: f32) -> Hsla { if paper() { hsla(0., 0., 0., a * 0.9) } else { hsla(0., 0., 1., a) } }

pub fn fg() -> Rgb { if mode() == 2 { PAPER_FG } else { FG } }
pub fn bg() -> Rgb { if mode() == 2 { PAPER_BG } else { BG } }
pub fn cursor() -> Rgb { if mode() == 2 { PAPER_CURSOR } else { CURSOR } }
pub fn ansi(i: usize) -> Rgb { if mode() == 2 { PAPER_ANSI[i] } else { ANSI[i] } }

pub fn text() -> Hsla { if paper() { hsla(0., 0., 0.08, 1.) } else { hsla(0., 0., 0.96, 1.) } }
pub fn text_dim() -> Hsla { if paper() { hsla(0., 0., 0.36, 1.) } else { hsla(0., 0., 0.62, 1.) } }
pub fn text_faint() -> Hsla { if paper() { hsla(0., 0., 0.52, 1.) } else { hsla(0., 0., 0.46, 1.) } }
pub fn icon() -> Hsla { if paper() { hsla(0., 0., 0.28, 1.) } else { hsla(0., 0., 0.82, 1.) } }
pub fn hairline() -> Hsla { wash(0.13) }
pub fn pill_bg() -> Hsla { rgba(0x111113ff).into() }
pub fn pill_border() -> Hsla { hsla(0., 0., 1., 0.12) }
pub fn glass_tint() -> Hsla { rgba(0x0a07065c).into() }
pub fn glass_border() -> Hsla { hsla(0., 0., 1., 0.10) }
pub fn selected_row() -> Hsla { rgba(0x222c48e6).into() }
pub fn selected_border() -> Hsla { rgba(0x5a6fa04d).into() }
pub fn hover_row() -> Hsla { wash(0.05) }
pub fn green() -> Hsla { rgba(0x5fd38dff).into() }
pub fn purple() -> Hsla { rgba(0xa78bfaff).into() }

pub const FOLDER_COLORS: [u32; 5] = [0xe0a061ff, 0x6ca7ffff, 0x5fd38dff, 0xff8fa3ff, 0xc792eaff];
pub fn press_row() -> Hsla { wash(0.10) }
pub fn menu_tint() -> Hsla { rgba(0x0806052e).into() }
pub fn menu_hover() -> Hsla { hsla(0., 0., 1., 0.07) }
pub fn menu_selected() -> Hsla { hsla(0., 0., 1., 0.11) }
pub fn caret() -> Hsla { rgba(0xe8c547ff).into() }
pub fn attention() -> Hsla { rgba(0xe8c547ff).into() }
pub fn accent() -> Hsla { rgba(0xe8894aff).into() }
pub fn text_soft() -> Hsla { if paper() { hsla(0., 0., 0.22, 1.) } else { hsla(0., 0., 0.80, 1.) } }
pub fn blue() -> Hsla { rgba(0x6ca7ffff).into() }
pub fn drop_fill() -> Hsla { rgba(0x2f5bd833).into() }
pub fn drop_border() -> Hsla { rgba(0x5b8cffd9).into() }
pub fn float_border() -> Hsla { rgba(0x5d74b8cc).into() }
pub fn seam() -> Hsla { wash(0.07) }
pub fn seam_hover() -> Hsla { wash(0.22) }
pub fn rec() -> Hsla { rgba(0xff5f57ff).into() }
pub fn selection() -> Hsla { rgba(0x5b8cff52).into() }

// ---------- chrome ink that follows what's behind the glass ----------

thread_local! {
    /// Set while an overlay draws: is the glass sitting on something light?
    static ON_LIGHT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_on_light(light: bool) {
    ON_LIGHT.with(|l| l.set(light));
}

fn light() -> bool {
    ON_LIGHT.with(|l| l.get())
}

/// Icon at rest on a pill or the dock.
pub fn ink() -> Hsla { if light() { hsla(0., 0., 0.10, 0.80) } else { hsla(0., 0., 0.76, 1.) } }
/// Icon that's switched on.
pub fn ink_on() -> Hsla { if light() { hsla(0., 0., 0.0, 1.) } else { text() } }
/// Icon with nothing to do.
pub fn ink_off() -> Hsla { if light() { hsla(0., 0., 0.0, 0.40) } else { hsla(0., 0., 0.44, 1.) } }
pub fn ink_dim() -> Hsla { if light() { hsla(0., 0., 0.10, 0.62) } else { text_dim() } }
pub fn ink_hover() -> Hsla { if light() { hsla(0., 0., 0., 0.07) } else { hover_row() } }
pub fn ink_press() -> Hsla { if light() { hsla(0., 0., 0., 0.12) } else { press_row() } }
pub fn ink_line() -> Hsla { if light() { hsla(0., 0., 0., 0.16) } else { hairline() } }
/// Faint ring under a dock chip.
pub fn ink_track(focused: bool) -> Hsla { if light() { hsla(0., 0., 0., if focused { 0.22 } else { 0.12 }) } else { hsla(0., 0., 1., if focused { 0.16 } else { 0.09 }) } }
