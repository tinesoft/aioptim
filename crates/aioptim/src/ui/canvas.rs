//! The prototype's drawing API (`put`, `text`, `rt`, `fill`, `box`, `bar`, `chip`, `reg`) over a
//! ratatui `Buffer`, ported from aigrep, so each `v*()` method ports line by line. Coordinates are
//! signed, and anything outside the frame is clipped.

use aioptim_core::HarnessId;
use ratatui::buffer::{Buffer, Cell};
use ratatui::style::{Color, Modifier};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::Click;
use crate::theme::Palette;

pub struct Canvas<'a> {
    buf: &'a mut Buffer,
    pub p: Palette,
    /// The clickable regions, drawn again with each frame.
    pub hits: Vec<(Rect, Click)>,
}

/// A rectangle with signed coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The last row and column.
    pub fn bottom(&self) -> i32 {
        self.y + self.h - 1
    }

    pub fn right(&self) -> i32 {
        self.x + self.w - 1
    }
}

/// How many cells a text takes.
pub fn width(s: &str) -> i32 {
    s.width() as i32
}

/// `s` cut to `w` cells, ending in `…` when cut.
pub fn clip(s: &str, w: i32) -> String {
    if width(s) <= w {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut left = w - 1;
    for c in s.chars() {
        left -= c.width().unwrap_or(0) as i32;
        if left < 0 {
            break;
        }
        out.push(c);
    }
    if w > 0 {
        out.push('…');
    }
    out
}

/// Lines of at most `w` cells. A word that is longer is cut.
pub fn wrap(s: &str, w: i32) -> Vec<String> {
    let mut out = vec![];
    let mut line = String::new();
    for word in s.split_whitespace() {
        if !line.is_empty() && width(&line) + 1 + width(word) > w {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&clip(word, w));
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// `s` in pieces of at most `w` cells, cut after a space where there is one. Nothing is left
/// out: this is for text to agree to.
pub fn pieces(s: &str, w: i32) -> Vec<String> {
    let mut out = vec![];
    let mut line = String::new();
    for c in s.chars() {
        if !line.is_empty() && width(&line) + c.width().unwrap_or(0) as i32 > w {
            // An indent isn't a place to cut.
            let words = line.trim_start().len();
            let cut = line.rfind(' ').map(|at| at + 1);
            let cut = cut
                .filter(|at| *at > line.len() - words)
                .unwrap_or(line.len());
            let rest = line.split_off(cut);
            out.push(std::mem::replace(&mut line, rest));
        }
        line.push(c);
    }
    out.push(line);
    out
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut Buffer, p: Palette) -> Self {
        Canvas {
            buf,
            p,
            hits: vec![],
        }
    }

    pub fn cols(&self) -> i32 {
        i32::from(self.buf.area.width)
    }

    pub fn rows(&self) -> i32 {
        i32::from(self.buf.area.height)
    }

    fn cell(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        if x < 0 || y < 0 || x >= self.cols() || y >= self.rows() {
            return None;
        }
        let a = self.buf.area;
        Some(&mut self.buf[(a.x + x as u16, a.y + y as u16)])
    }

    /// One glyph. `bg: None` keeps the cell's background.
    pub fn put(&mut self, x: i32, y: i32, ch: char, fg: Color, bg: Option<Color>, bold: bool) {
        // Session text can hold control characters, which could rewrite the terminal.
        let ch = if ch.is_control() { ' ' } else { ch };
        if let Some(c) = self.cell(x, y) {
            c.set_char(ch);
            c.fg = fg;
            if let Some(bg) = bg {
                c.bg = bg;
            }
            c.modifier = if bold {
                Modifier::BOLD
            } else {
                Modifier::empty()
            };
        }
    }

    /// Writes `s` from `x`; returns its width.
    pub fn text(&mut self, x: i32, y: i32, s: &str, fg: Color, bg: Option<Color>, b: bool) -> i32 {
        let mut i = 0;
        for ch in s.chars() {
            let w = if ch.is_control() {
                1
            } else {
                ch.width().unwrap_or(0) as i32
            };
            if w == 0 {
                continue;
            }
            self.put(x + i, y, ch, fg, bg, b);
            if w == 2 {
                self.put(x + i + 1, y, ' ', fg, bg, b);
            }
            i += w;
        }
        i
    }

    /// Writes `s` so that it ends at column `xr`; returns its width.
    pub fn rt(&mut self, xr: i32, y: i32, s: &str, fg: Color, bg: Option<Color>, b: bool) -> i32 {
        self.text(xr - width(s) + 1, y, s, fg, bg, b)
    }

    pub fn fill(&mut self, r: Rect, bg: Color) {
        let fg = self.p.fg;
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                self.put(x, y, ' ', fg, Some(bg), false);
            }
        }
    }

    /// A rounded box with a `┤ title ├`; the one in focus has the accent.
    pub fn boxed(&mut self, r: Rect, title: &str, on: bool) {
        if r.w < 2 || r.h < 2 {
            return;
        }
        let (fg, title_fg) = if on {
            (self.p.accent, self.p.accent)
        } else {
            (self.p.border, self.p.fg)
        };
        let (right, bottom) = (r.right(), r.bottom());
        for x in r.x + 1..right {
            self.put(x, r.y, '─', fg, None, false);
            self.put(x, bottom, '─', fg, None, false);
        }
        for y in r.y + 1..bottom {
            self.put(r.x, y, '│', fg, None, false);
            self.put(right, y, '│', fg, None, false);
        }
        self.put(r.x, r.y, '╭', fg, None, false);
        self.put(right, r.y, '╮', fg, None, false);
        self.put(r.x, bottom, '╰', fg, None, false);
        self.put(right, bottom, '╯', fg, None, false);
        if !title.is_empty() {
            let t = format!(" {} ", clip(title, r.w - 8));
            self.put(r.x + 2, r.y, '┤', fg, None, false);
            let n = self.text(r.x + 3, r.y, &t, title_fg, None, true);
            self.put(r.x + 3 + n, r.y, '├', fg, None, false);
        }
    }

    /// ` cla ` in the harness's colours; returns 5.
    pub fn chip(&mut self, x: i32, y: i32, h: HarnessId) -> i32 {
        let (fg, bg) = self.p.chip(h);
        self.text(x, y, &format!(" {} ", h.code()), fg, Some(bg), true)
    }

    /// A `━─` bar; any value over zero shows one cell.
    pub fn bar(&mut self, x: i32, y: i32, v: f64, w: i32, col: Color, bg: Option<Color>) {
        let w = w.max(0);
        let least = i32::from(v > 0.0).min(w);
        let f = ((v * f64::from(w)).round() as i32).clamp(least, w);
        let border = self.p.border;
        self.text(x, y, &"━".repeat(f as usize), col, bg, true);
        self.text(x + f, y, &"─".repeat((w - f) as usize), border, bg, false);
    }

    /// An upright bar, `cells` wide and up to `h` rows high, that stands on row `y`.
    pub fn column(&mut self, x: i32, y: i32, v: f64, h: i32, cells: usize, col: Color) {
        let high = v * f64::from(h);
        for j in 0..h {
            let left = high - f64::from(j);
            if left <= 0.0 {
                break;
            }
            let block = if left >= 1.0 {
                '█'
            } else {
                ['▁', '▂', '▃', '▄', '▅', '▆', '▇'][(left * 7.0) as usize]
            };
            self.text(x, y - j, &block.to_string().repeat(cells), col, None, false);
        }
    }

    /// The background and the mark of a selected row, `h` rows high.
    pub fn selected(&mut self, r: Rect, active: bool) {
        let p = self.p;
        self.fill(r, p.sel);
        let mark = if active { p.accent } else { p.faint };
        for y in r.y..r.y + r.h {
            self.put(r.x, y, '▌', mark, Some(p.sel), false);
        }
    }

    /// Makes a region clickable. The last one registered under a cell wins.
    pub fn reg(&mut self, x: i32, y: i32, w: i32, h: i32, click: Click) {
        self.hits.push((Rect::new(x, y, w, h), click));
    }

    /// Mixes everything drawn so far into the backdrop, but for the row of the key hints, whose
    /// keys stay clickable.
    pub fn behind_modal(&mut self, hints: i32) {
        let p = self.p;
        for y in (0..self.rows()).filter(|y| *y != hints) {
            for x in 0..self.cols() {
                if let Some(c) = self.cell(x, y) {
                    c.fg = p.behind_modal(c.fg);
                    c.bg = p.behind_modal(c.bg);
                    c.modifier = Modifier::empty();
                }
            }
        }
        self.hits.retain(|(r, _)| r.y == hints);
    }
}
