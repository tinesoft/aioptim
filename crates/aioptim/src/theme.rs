//! Design tokens (the prototype's `THEMES`, `ACCENTS` and `H` chip table) as ratatui colours,
//! ported from aigrep's `theme.rs`, with named colours for terminals without truecolor.

use aioptim_core::{Accent, Env, HarnessId, ThemeMode, Tier};
use ratatui::style::Color;

/// Whether the terminal advertises truecolor support.
pub fn truecolor(env: &Env) -> bool {
    matches!(env.var("COLORTERM"), Some("truecolor" | "24bit"))
}

const fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The full token set for one theme, accent and colour depth.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub mode: ThemeMode,
    pub truecolor: bool,
    pub bg: Color,
    pub panel: Color,
    pub panel_alt: Color,
    pub fg: Color,
    pub dim: Color,
    pub faint: Color,
    pub border: Color,
    pub sel: Color,
    pub sel_fg: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
    pub info: Color,
    pub header_bg: Color,
    pub add_bg: Color,
    pub del_bg: Color,
    pub accent: Color,
}

impl Palette {
    pub fn new(mode: ThemeMode, accent: Accent, truecolor: bool) -> Self {
        let c = |v: u32, named: Color| if truecolor { rgb(v) } else { named };
        let (dark, light, named) = match accent {
            Accent::Teal => (0x5fd6bf, 0x157a6c, Color::Cyan),
            Accent::Indigo => (0x93a4ff, 0x5159d4, Color::Blue),
            Accent::Amber => (0xe6b552, 0x8f5c0c, Color::Yellow),
        };
        match mode {
            ThemeMode::Dark => Palette {
                mode,
                truecolor,
                bg: c(0x101013, Color::Reset),
                panel: c(0x16161b, Color::Reset),
                panel_alt: c(0x1c1c23, Color::Black),
                fg: c(0xd7d7dc, Color::White),
                dim: c(0x9a9aa5, Color::Gray),
                faint: c(0x777784, Color::DarkGray),
                border: c(0x2c2c35, Color::DarkGray),
                sel: c(0x23232e, Color::DarkGray),
                sel_fg: c(0xf0f0f5, Color::White),
                good: c(0x84d48f, Color::Green),
                warn: c(0xe3b673, Color::Yellow),
                bad: c(0xef8c7d, Color::Red),
                info: c(0x7cc2e8, Color::Cyan),
                header_bg: c(0x0b0b0e, Color::Black),
                add_bg: c(0x15251a, Color::Reset),
                del_bg: c(0x2b1917, Color::Reset),
                accent: c(dark, named),
            },
            ThemeMode::Light => Palette {
                mode,
                truecolor,
                bg: c(0xf4f1ea, Color::Reset),
                panel: c(0xfbf9f4, Color::Reset),
                panel_alt: c(0xefece4, Color::Gray),
                fg: c(0x2c2a26, Color::Black),
                dim: c(0x625e57, Color::DarkGray),
                faint: c(0x77726a, Color::DarkGray),
                border: c(0xd3cdbf, Color::Gray),
                sel: c(0xe8e3d6, Color::Gray),
                sel_fg: c(0x1b1a17, Color::Black),
                good: c(0x257532, Color::Green),
                warn: c(0x8a5510, Color::Yellow),
                bad: c(0xb23f2e, Color::Red),
                info: c(0x2f6f9c, Color::Blue),
                header_bg: c(0xebe7dd, Color::Gray),
                add_bg: c(0xe1efdc, Color::Reset),
                del_bg: c(0xf7e0da, Color::Reset),
                accent: c(light, named),
            },
        }
    }

    /// `(text, background)` of a harness chip (the prototype's `H[h].d` and `H[h].l`).
    pub fn chip(&self, h: HarnessId) -> (Color, Color) {
        if !self.truecolor {
            return (Color::Black, ANSI_CHIPS[h as usize % ANSI_CHIPS.len()]);
        }
        let (dark, light) = chip(h);
        let (fg, bg) = match self.mode {
            ThemeMode::Dark => dark,
            ThemeMode::Light => light,
        };
        (rgb(fg), rgb(bg))
    }

    /// `●` full, `◐` tokens, `○` behaviour.
    pub fn tier(&self, tier: Tier) -> (&'static str, Color) {
        match tier {
            Tier::Full => ("●", self.good),
            Tier::Tokens => ("◐", self.warn),
            Tier::Behaviour => ("○", self.dim),
        }
    }

    /// What a modal does to the screen behind it (the prototype's `mix`). Named colours can't be
    /// mixed, so they turn dark grey.
    pub fn behind_modal(&self, color: Color) -> Color {
        let base = match self.mode {
            ThemeMode::Dark => 8.0,
            ThemeMode::Light => 236.0,
        };
        let mix = |v: u8| (f32::from(v) * 0.45 + base * 0.55).round() as u8;
        match color {
            Color::Rgb(r, g, b) => Color::Rgb(mix(r), mix(g), mix(b)),
            Color::Reset => Color::Reset,
            _ => Color::DarkGray,
        }
    }
}

const ANSI_CHIPS: [Color; 12] = [
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
];

type ChipPair = (u32, u32);

/// `((dark text, background), (light text, background))`.
fn chip(h: HarnessId) -> (ChipPair, ChipPair) {
    use HarnessId::*;
    match h {
        Cla => ((0xf2a57e, 0x45210f), (0x8c3f1c, 0xf7dccd)),
        Cdx => ((0x8fe0c9, 0x0f3a31), (0x0d6352, 0xcdeee4)),
        Opc => ((0x9ddf8c, 0x173a12), (0x2d6f20, 0xd8f0d1)),
        Kil => ((0xb0d98c, 0x263a14), (0x3f6a1c, 0xe0efd2)),
        Qwn => ((0xc4eaa6, 0x2a3d1c), (0x456b25, 0xe6f3da)),
        Gse => ((0x9fe6c9, 0x143c30), (0x1f6a52, 0xd6f2e7)),
        Fdr => ((0x93dbc0, 0x143a2f), (0x22684f, 0xd5efe5)),
        Cln => ((0x8fe2b4, 0x123a26), (0x1c6e45, 0xd3f1e1)),
        Cnt => ((0xd8eea8, 0x383f1b), (0x5a6a1e, 0xeef4d6)),
        Cur => ((0x8cbcf0, 0x102f4f), (0x245f99, 0xd6e6f7)),
        Cpv => ((0xd9c8f7, 0x3a2c57), (0x4a2f85, 0xf0e8fb)),
        Cpc => ((0xc3a8f2, 0x2c1f47), (0x5b3a9e, 0xe8ddf7)),
        Grk => ((0xd9d9e2, 0x2f2f38), (0x34343c, 0xe4e4ea)),
        Vib => ((0xf497a6, 0x47161f), (0x9b2c43, 0xf8d8de)),
        Kir => ((0xa9b9f6, 0x1a2350), (0x34479f, 0xdde2f9)),
        Agy => ((0xf6dca2, 0x4a3a12), (0x6b4c0a, 0xfaefd5)),
        Zed => ((0xb9cae2, 0x25303f), (0x41536f, 0xe2e8f0)),
        Dvn => ((0x93d3f0, 0x0f3546), (0x17637f, 0xd2ecf6)),
        Aid => ((0xbde38f, 0x2b3a12), (0x4a6f1a, 0xe5f1d3)),
    }
}
