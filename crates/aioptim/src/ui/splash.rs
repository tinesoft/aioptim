//! The first scan.

use ratatui::crossterm::event::KeyCode;

use super::canvas::{width, Canvas};
use super::percent;
use crate::app::{App, Click};

/// How much of the bar is reading; the rest is ranking the fixes.
const READING: f64 = 0.85;

pub(super) fn draw(c: &mut Canvas, app: &App) {
    let p = c.p;
    let x = (c.cols() - 64) / 2;
    let y = ((c.rows() - 24) / 2).clamp(1, 8);
    let art = ["     ▂▂", "  ▂▂ ██", "  ██ ██ ▂▂", "  ██ ██ ██"];
    for (i, line) in art.into_iter().enumerate() {
        c.text(x + 24, y + i as i32, line, p.accent, None, false);
    }
    c.text(x + 22, y + 5, "AI Optimizer", p.fg, None, true);
    let promise = "Reading your sessions. Nothing leaves this machine.";
    c.text(x + 9, y + 7, promise, p.dim, None, false);

    let progress = app.scan.progress;
    let (done, total) = progress.map_or((0, 0), |s| (s.done, s.total));
    let read = match (app.scan.done, total) {
        (true, _) => 1.0,
        (_, 0) => 0.0,
        _ => done as f64 / total as f64,
    };
    let right = x + 61;
    c.bar(x, y + 10, read * READING, 56, p.accent, None);
    c.rt(right, y + 10, &percent(read * READING), p.fg, None, false);

    let (found, read) = (progress.is_some(), app.scan.done);
    let steps = [
        ("Find sessions", format!("{total} files"), found, true),
        (
            "Read tokens, tool calls and errors",
            format!("{done} of {total}"),
            read,
            found,
        ),
        // These two are one step to the core, so they are under way together.
        (
            "Read AGENTS.md, CLAUDE.md and settings",
            String::new(),
            false,
            read,
        ),
        (
            "Compare sessions and rank fixes",
            String::new(),
            false,
            read,
        ),
    ];
    for (i, (what, detail, done, on)) in steps.into_iter().enumerate() {
        let y = y + 13 + i as i32 * 2;
        let (mark, fg) = match (done, on) {
            (true, _) => ("✓", p.good),
            (_, true) => ("▸", p.accent),
            _ => ("·", p.faint),
        };
        c.text(x, y, mark, fg, None, false);
        let fg = if done || on { p.fg } else { p.dim };
        c.text(x + 2, y, what, fg, None, false);
        if found && (done || on) {
            c.rt(right, y, &detail, p.dim, None, false);
        }
    }
    let y = (y + 24).min(c.rows() - 2);
    let skip = "skip, and keep reading in the back";
    c.text(x + 14, y, "esc", p.accent, None, true);
    c.text(x + 18, y, skip, p.dim, None, false);
    c.reg(x + 14, y, 4 + width(skip), 1, Click::Press(KeyCode::Esc));
}
