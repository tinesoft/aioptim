//! Before and after: whether the fixes that were applied work.

use aioptim_core::{AppliedFix, FixKind, FixResult};
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;

use super::canvas::{clip, Canvas, Rect};
use super::{day, paragraph, position, scrolled, strip};
use crate::app::{App, Click};
use crate::theme::Palette;

/// Sessions it takes to compare, as the spec has it.
const ENOUGH: u32 = 10;

pub(super) fn draw(c: &mut Canvas, app: &App) {
    strip(c, app);
    let (cols, rows) = (c.cols(), c.rows());
    list(c, app, Rect::new(3, 6, cols - 6, 12));
    let b = Rect::new(3, 19, cols - 6, rows - 23);
    match app.applied.get(app.result) {
        Some(a) => trend(c, app, a, b),
        None => c.boxed(b, "", false),
    }
}

fn result(a: &AppliedFix, p: &Palette) -> (String, Color) {
    let moved = |after: f64| {
        let by = (after - a.before).abs() / a.before;
        // From nothing to something has no percentage.
        if by.is_finite() {
            format!("{:.0}% ", by * 100.0)
        } else {
            String::new()
        }
    };
    let after = a.after.unwrap_or(a.before);
    match a.result {
        FixResult::TooEarly => ("… too early".to_owned(), p.dim),
        FixResult::NotMeasured => ("not measured".to_owned(), p.dim),
        FixResult::Lower => (format!("↓ {}lower", moved(after)), p.good),
        FixResult::NoChange => ("= no change".to_owned(), p.warn),
        FixResult::Higher => (format!("↑ {}higher", moved(after)), p.bad),
    }
}

/// `18.4`, or `0.05` for a rate that would round to nothing.
fn rate(v: f64) -> String {
    if v > 0.0 && v < 0.1 {
        format!("{v:.2}")
    } else {
        format!("{v:.1}")
    }
}

fn list(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    c.boxed(b, "Applied fixes", true);
    let alt = Some(p.panel_alt);
    c.fill(Rect::new(b.x + 1, b.y + 1, b.w - 2, 1), p.panel_alt);
    // From the right, so that a wide terminal gives the room to the title.
    let r = b.right();
    let (project, on_day) = (r - 86, r - 68);
    let (before, after, sessions, outcome) = (r - 48, r - 36, r - 21, r - 17);
    c.text(6, b.y + 1, "fix", p.dim, alt, false);
    c.text(project, b.y + 1, "project", p.dim, alt, false);
    c.text(on_day, b.y + 1, "applied", p.dim, alt, false);
    c.rt(before, b.y + 1, "before", p.dim, alt, false);
    c.rt(after, b.y + 1, "after", p.dim, alt, false);
    c.rt(sessions, b.y + 1, "sessions", p.dim, alt, false);
    c.text(outcome, b.y + 1, "result", p.dim, alt, false);
    if app.applied.is_empty() {
        let text = "No fix is applied yet. Press 1, open a finding, and press a.";
        c.text(6, b.y + 3, text, p.dim, None, false);
        return;
    }
    let room = ((b.h - 3) / 2).max(1) as usize;
    let top = scrolled(&app.top.results, app.result, room, app.applied.len());
    for (i, a) in app.applied.iter().enumerate().skip(top).take(room) {
        let y = b.y + 3 + (i - top) as i32 * 2;
        let on = i == app.result;
        if on {
            c.selected(Rect::new(b.x + 1, y, b.w - 2, 1), true);
        }
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(6, y, &clip(&a.title, project - 8), fg, None, on);
        let name = if a.global {
            "global setup".to_owned()
        } else {
            app.name(&a.project)
        };
        c.text(project, y, &clip(&name, 17), p.dim, None, false);
        c.text(on_day, y, &day(a.applied), p.dim, None, false);
        let was = match a.result {
            FixResult::NotMeasured => "—".to_owned(),
            _ => rate(a.before),
        };
        c.rt(before, y, &was, p.fg, None, false);
        let now = a.after.map_or("—".to_owned(), rate);
        c.rt(after, y, &now, p.fg, None, false);
        c.rt(sessions, y, &a.sessions.to_string(), p.dim, None, false);
        let (text, fg) = result(a, &p);
        c.text(outcome, y, &text, fg, None, true);
        c.reg(b.x + 1, y, b.w - 2, 1, Click::Applied(i));
    }
    position(c, b, top, room, app.applied.len());
}

fn trend(c: &mut Canvas, app: &App, a: &AppliedFix, b: Rect) {
    let p = c.p;
    c.boxed(b, &format!("{} · {} a session", a.title, a.unit), false);
    // The bars stand in the first 65 columns: 6 before, a line, 6 after.
    let floor = b.bottom() - 4;
    let high = (floor - b.y - 3).clamp(1, 9);
    let (left, right) = (8, 42);
    let all = a.trend_before.iter().chain(&a.trend_after);
    let most = all.copied().fold(0.0, f64::max);
    let sides = [
        (left, &a.trend_before, p.faint),
        (right, &a.trend_after, p.accent),
    ];
    for (x, values, fg) in sides {
        for (i, v) in values.iter().enumerate() {
            let x = x + i as i32 * 5;
            if most > 0.0 {
                c.column(x, floor, v / most, high, 4, fg);
            }
            c.text(x, floor + 1, &rate(*v), p.dim, None, false);
        }
    }
    if a.result == FixResult::NotMeasured {
        let text = if a.rule.is_retro() {
            "A model found this, and no rule counts it, so there is nothing to draw."
        } else {
            "No session from the 30 days before the fix shows this, so there is nothing to compare \
             with."
        };
        paragraph(c, (8, b.y + 5, 60), floor, text, p.dim);
    } else if a.trend_before.is_empty() && a.trend_after.is_empty() {
        let text = "This rule reads your setup, not what happened in each session, so there is \
                    nothing to draw.";
        paragraph(c, (8, b.y + 5, 60), floor, text, p.dim);
    } else {
        c.text(left, b.y + 2, "before", p.dim, None, false);
        for y in b.y + 3..=floor + 1 {
            c.put(39, y, '┊', p.dim, None, false);
        }
        let since = format!("after {}", day(a.applied));
        c.text(right, b.y + 2, &since, p.dim, None, false);
        if a.after.is_none() {
            let text = format!("needs {ENOUGH} sessions, has {}", a.sessions);
            c.text(right, b.y + 3, &text, p.dim, None, false);
        }
    }

    let (x, w) = (78, b.right() - 81);
    let (text, fg) = result(a, &p);
    c.text(x, b.y + 3, &text, fg, None, true);
    let habit = a.kind == FixKind::Habit;
    let text = match a.result {
        FixResult::TooEarly => {
            "There are not enough sessions since the fix to compare. The result shows after 10."
        }
        FixResult::NotMeasured if a.rule.is_retro() => {
            "Run another retro to see whether it still finds this."
        }
        FixResult::NotMeasured => "If it happens again, the finding comes back.",
        FixResult::Lower => {
            "Sessions after the fix do this less often. Other changes in the same weeks may have \
             helped too."
        }
        _ if habit => {
            "The habit has not made this rarer. Other changes in the same weeks may play a part."
        }
        _ => {
            "This happens as often as before, or more. Other changes in the same weeks may play \
             a part, but a check that runs by itself is often the better fix."
        }
    };
    let y = paragraph(c, (x, b.y + 5, w), b.bottom() - 3, text, p.fg) + 1;
    let next = app.finding(&a.finding).filter(|f| f.is_open());
    if a.failed() && next.is_some() {
        let n = c.text(x, y, "enter", p.accent, None, true);
        let what = if habit {
            "opens the finding"
        } else {
            "opens the stronger fix"
        };
        let m = c.text(x + n + 1, y, what, p.dim, None, false);
        c.reg(x, y, n + 1 + m, 1, Click::Press(KeyCode::Enter));
    }
}
