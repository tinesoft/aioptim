//! Drawing, one module for each of the prototype's `v*()` methods. [`App`] owns every change; this
//! only draws it and returns the clickable regions.
//!
//! At 132×40, the prototype's grid: header row 0 · summary rows 2–4 · content rows 6–35 · key
//! hints row 37 · status row 39 · side margins 3. Other sizes keep the top rows and give the
//! content what is left; below [`MIN_W`]×[`MIN_H`] only a message is drawn.

pub mod canvas;
mod chrome;
mod finding;
mod fixes;
mod modals;
mod proof;
mod sessions;
mod settings;
mod sources;
mod spend;
mod splash;

use std::cell::Cell;

use aioptim_core::{Finding, FixKind, Group, Impact, RuleId, Verdict};
use chrono::{DateTime, Local, Utc};
use ratatui::style::Color;
use ratatui::Frame;

use crate::app::{App, Click, View};
use crate::text::{dollars, time};
use crate::theme::Palette;
use canvas::{clip, width, Canvas, Rect};

pub const MIN_W: u16 = 100;
pub const MIN_H: u16 = 30;

pub(crate) fn draw(app: &App, frame: &mut Frame) -> Vec<(Rect, Click)> {
    let area = frame.area();
    let p = app.palette();
    let mut c = Canvas::new(frame.buffer_mut(), p);
    let (cols, rows) = (c.cols(), c.rows());
    c.fill(Rect::new(0, 0, cols, rows), p.bg);
    if area.width < MIN_W || area.height < MIN_H {
        let need = format!("aioptim needs {MIN_W}×{MIN_H}, and this one is {cols}×{rows}");
        c.text(1, 1, "This terminal is too small", p.warn, None, true);
        c.text(1, 2, &need, p.dim, None, false);
        return c.hits;
    }
    if app.view == View::Splash {
        splash::draw(&mut c, app);
    } else {
        chrome::header(&mut c, app);
        match app.view {
            View::Splash => {}
            View::Fixes => fixes::draw(&mut c, app),
            View::Finding => finding::draw(&mut c, app),
            View::Spend => spend::draw(&mut c, app),
            View::Sessions => sessions::draw(&mut c, app),
            View::Proof => proof::draw(&mut c, app),
            View::Sources => sources::draw(&mut c, app),
            View::Settings => settings::draw(&mut c, app),
        }
        chrome::hints(&mut c, app);
        chrome::status(&mut c, app);
    }
    if let Some(toast) = &app.toast {
        chrome::toast(&mut c, toast);
    }
    if let Some(modal) = app.modal {
        modals::draw(&mut c, app, modal);
    }
    c.hits
}

/// The glyph, name and colour of a group of rules.
fn category(group: Group, p: &Palette) -> (&'static str, &'static str, Color) {
    match group {
        Group::Tokens => ("◆", "tokens", p.accent),
        Group::Wandering => ("↻", "wandering", p.info),
        Group::Steering => ("§", "steering", p.good),
        Group::Corrections => ("»", "corrections", p.warn),
    }
}

/// The mark, name and colour of an impact.
fn impact(impact: Impact, p: &Palette) -> (&'static str, &'static str, Color) {
    match impact {
        Impact::High => ("▲", "high", p.bad),
        Impact::Medium => ("■", "med", p.warn),
        Impact::Low => ("▪", "low", p.dim),
        Impact::Unknown => ("·", "n/a", p.faint),
    }
}

/// What a finding's rule isn't sure of, or what the retro said about it.
fn doubt(f: &Finding, p: &Palette) -> (&'static str, Color) {
    match f.retro {
        Some(Verdict::Found) => (" · from the retro", p.info),
        Some(Verdict::Confirmed { .. }) => (" · confirmed by the retro", p.info),
        Some(Verdict::Dismissed { .. }) => (" · dismissed by the retro", p.dim),
        None if f.possible.is_some() => (" · possible", p.warn),
        None => ("", p.dim),
    }
}

fn kind(kind: FixKind) -> &'static str {
    match kind {
        FixKind::Check => "check",
        FixKind::Config => "config",
        FixKind::Pointer => "pointer",
        FixKind::Skill => "skill",
        FixKind::Rule => "rule",
        FixKind::Habit => "habit",
    }
}

/// A rule in words: `retry loop`.
fn rule(rule: RuleId) -> String {
    match rule {
        RuleId::ReRead => "re-read".to_owned(),
        RuleId::UnusedMcp => "unused MCP".to_owned(),
        RuleId::EditRevert => "edit and revert".to_owned(),
        rule => rule.name().replace('-', " "),
    }
}

/// `Dec 21`.
fn day(date: DateTime<Utc>) -> String {
    date.with_timezone(&Local).format("%b %d").to_string()
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

/// Whether aioptim can write this fix itself.
fn can_apply(f: &Finding) -> bool {
    f.is_open() && !f.fix.edits.is_empty()
}

/// A row of a diff: a line, or a piece of one that is too long.
struct DiffRow {
    sign: char,
    /// The sign shows on the first row of a line.
    first: bool,
    text: String,
}

/// A line of a diff as the rows it takes, `w` cells wide with the sign.
fn diff_rows(sign: char, line: &str, w: i32) -> Vec<DiffRow> {
    let line = line.replace('\t', "  ");
    let pieces = canvas::pieces(&line, w - 4).into_iter().enumerate();
    pieces
        .map(|(i, text)| DiffRow {
            sign,
            first: i == 0,
            text,
        })
        .collect()
}

/// Draws a row of a diff, `w` cells wide. A changed one has its own background.
fn diff_row(c: &mut Canvas, x: i32, y: i32, w: i32, row: &DiffRow) {
    let p = c.p;
    let (fg, text, bg) = match row.sign {
        '+' => (p.good, p.fg, Some(p.add_bg)),
        '−' => (p.bad, p.fg, Some(p.del_bg)),
        _ => (p.dim, p.dim, None),
    };
    if let Some(bg) = bg {
        c.fill(Rect::new(x, y, w, 1), bg);
    }
    if row.first {
        c.put(x + 1, y, row.sign, fg, bg, true);
    }
    c.text(x + 3, y, &row.text, text, bg, false);
}

/// ` label ` as a button; returns the column of the next one.
fn button(c: &mut Canvas, x: i32, y: i32, label: &str, main: bool, click: Click) -> i32 {
    let p = c.p;
    // Without truecolor the background is the terminal's own, which can't be a text colour.
    let on_accent = if p.truecolor { p.bg } else { Color::Black };
    let (fg, bg) = if main {
        (on_accent, p.accent)
    } else {
        (p.fg, p.panel_alt)
    };
    let n = c.text(x, y, &format!(" {label} "), fg, Some(bg), main);
    c.reg(x, y, n, 1, click);
    x + n + 2
}

/// Wrapped text in `(x, y, width)`, down to row `last` at most; returns the row after it.
fn paragraph(c: &mut Canvas, r: (i32, i32, i32), last: i32, s: &str, fg: Color) -> i32 {
    let (x, mut y, w) = r;
    let lines = canvas::wrap(s, w);
    let room = (last - y + 1).max(0) as usize;
    for (i, line) in lines.iter().take(room).enumerate() {
        let cut = i + 1 == room && lines.len() > room;
        let line = if cut {
            format!("{}…", clip(line, w - 1).trim_end_matches('…'))
        } else {
            line.clone()
        };
        c.text(x, y, &line, fg, None, false);
        y += 1;
    }
    y
}

/// The first row to show so that the selected one is among the `room` rows on screen.
fn scrolled(top: &Cell<usize>, selected: usize, room: usize, n: usize) -> usize {
    let room = room.max(1);
    let at = top.get().max((selected + 1).saturating_sub(room));
    top.set(at.min(selected).min(n.saturating_sub(room)));
    top.get()
}

/// `3–9 of 14` on the lower border of a list that doesn't fit.
fn position(c: &mut Canvas, r: Rect, top: usize, room: usize, n: usize) {
    if n > room {
        let p = c.p;
        let label = format!(" {}–{} of {n} ", top + 1, (top + room).min(n));
        c.rt(r.right() - 2, r.bottom(), &label, p.dim, None, false);
    }
}

/// The summary at the top of the main views.
fn strip(c: &mut Canvas, app: &App) {
    let p = c.p;
    let panel = Some(p.panel);
    let cols = c.cols();
    c.fill(Rect::new(3, 2, cols - 6, 3), p.panel);
    c.put(3, 3, '▍', p.accent, panel, false);
    let window = app.window();
    let said = match (&app.report, &app.failed) {
        (None, Some(why)) => Some((format!("Can't read the database: {why}"), p.bad)),
        (None, None) => Some(("Working out what to change…".to_owned(), p.dim)),
        (Some(r), _) if r.global.is_none() => {
            let text = format!("No sessions {window}. Sources (S) shows what aioptim can read.");
            Some((text, p.dim))
        }
        _ => None,
    };
    if let Some((text, fg)) = said {
        c.text(6, 3, &clip(&text, cols - 14), fg, panel, false);
        return;
    }
    let Some(all) = app.report.as_ref().and_then(|r| r.global.as_ref()) else {
        return;
    };
    let (mut tokens, mut ms, mut usd, mut open) = (0, 0, None, 0);
    for f in app.open_findings() {
        open += 1;
        tokens += f.saving.tokens.unwrap_or(0);
        ms += f.saving.ms;
        if let Some(more) = f.saving.usd {
            *usd.get_or_insert(0.0) += more;
        }
    }
    let share = match all.tokens {
        Some(all) if all > 0 => tokens as f64 / all as f64,
        _ => 0.0,
    };
    let mut parts = vec![];
    if share > 0.0 {
        // It says "up to", so less than one is one.
        parts.push(format!("{} fewer tokens", percent(share.clamp(0.01, 1.0))));
    }
    if ms > 0 {
        parts.push(format!("{} less waiting", time(ms.min(all.active_ms))));
    }
    if parts.is_empty() {
        let text = match open {
            0 => format!("Nothing to fix {window}"),
            _ => "No estimate for what is left to fix".to_owned(),
        };
        c.text(6, 3, &text, p.fg, panel, true);
        return;
    }
    let mut x = 6 + c.text(6, 3, "Up to ", p.fg, panel, true);
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            x += c.text(x, 3, " and ", p.dim, panel, false);
        }
        x += c.text(x, 3, part, p.fg, panel, true);
    }
    let rest = format!(" {window}, if you apply every fix");
    x += c.text(x, 3, &rest, p.dim, panel, false);
    let right = match (app.dollars, usd) {
        (false, _) => "dollars hidden · $ shows them".to_owned(),
        (true, Some(usd)) if usd >= 0.005 => format!("about {} at API prices", dollars(usd)),
        // Nothing to speak of, paid by subscription, or no known price.
        (true, _) => String::new(),
    };
    if x + 2 + width(&right) < cols - 7 {
        c.rt(cols - 7, 3, &right, p.dim, panel, false);
    }
}
