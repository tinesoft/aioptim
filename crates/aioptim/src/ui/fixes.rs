//! The first screen: the projects, what to change in the selected one, and why.

use aioptim_core::{FixKind, LineChange};
use ratatui::crossterm::event::KeyCode;

use super::canvas::{clip, width, Canvas, Rect};
use super::{category, diff_row, diff_rows, doubt, impact, paragraph, percent, position, rule};
use super::{scrolled, strip, DiffRow};
use crate::app::{App, Click, Pane, CATEGORIES};
use crate::text::{plural, time};

pub(super) fn draw(c: &mut Canvas, app: &App) {
    strip(c, app);
    let (cols, rows) = (c.cols(), c.rows());
    let left = (cols - 90).clamp(30, 42);
    projects(c, app, Rect::new(3, 6, left, rows - 10));
    let (x, w) = (left + 4, cols - 7 - left);
    fixes(c, app, Rect::new(x, 6, w, rows - 21));
    preview(c, app, Rect::new(x, rows - 15, w, 11));
}

fn projects(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    let active = app.pane == Pane::Projects;
    c.boxed(b, "Projects", active);
    let (fixes, save) = (b.right() - 16, b.right() - 3);
    c.text(b.x + 3, b.y + 1, "project", p.faint, None, false);
    c.rt(fixes, b.y + 1, "fixes", p.faint, None, false);
    c.rt(save, b.y + 1, "could save", p.faint, None, false);

    let all = app.projects();
    let names = app.names();
    // Two lines are left for the heading of the global setup.
    let room = ((b.h - 5) / 3).max(1) as usize;
    let top = scrolled(&app.top.projects, app.project, room, all.len());
    let mut y = b.y + 3;
    for (i, project) in all.iter().enumerate().skip(top).take(room) {
        let (on, global) = (i == app.project, app.is_global(i));
        if global {
            y += 1;
            let text = "Applies to every project";
            c.text(b.x + 3, y, text, p.faint, None, false);
            y += 1;
        }
        if on {
            c.selected(Rect::new(b.x + 1, y, b.w - 2, 2), active);
        }
        let name = match names.get(project.path.as_str()) {
            Some(name) if !global => name.as_str(),
            _ => "Global setup",
        };
        let fg = if on { p.sel_fg } else { p.fg };
        let name = clip(name, fixes - b.x - 7);
        c.text(b.x + 3, y, &name, fg, None, on);
        let open = project.findings.iter().filter(|f| f.is_open());
        let n = open.count().to_string();
        c.rt(fixes, y, &n, p.dim, None, false);
        if project.tokens.is_some() {
            let share = project.saving.token_share.unwrap_or(0.0);
            c.rt(save, y, &percent(share), p.fg, None, true);
        } else {
            c.rt(save, y, "no tokens", p.faint, None, false);
        }
        let sessions = plural(project.sessions, "session");
        let mut x = b.x + 3;
        for h in &project.harnesses {
            if x + 6 + width(&sessions) > save {
                break;
            }
            x += c.chip(x, y + 1, *h) + 1;
        }
        c.text(x, y + 1, &sessions, p.dim, None, false);
        c.reg(b.x + 1, y, b.w - 2, 2, Click::Project(i));
        y += 3;
    }
    position(c, b, top, room, all.len());
}

fn fixes(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    let active = app.pane == Pane::Fixes;
    let project = app.selected_project();
    let title = match project {
        None => "Fixes".to_owned(),
        Some(_) if app.is_global(app.project) => "Fixes for your global setup".to_owned(),
        Some(project) => format!("Fixes for {}", app.name(&project.path)),
    };
    c.boxed(b, &title, active);
    let mut x = b.x + 3;
    for group in CATEGORIES {
        let on = app.category == group;
        let label = match group.map(|g| category(g, &p)) {
            None => " all ".to_owned(),
            Some((glyph, name, _)) => format!(" {glyph} {name} "),
        };
        let (fg, bg) = if on {
            (p.accent, Some(p.sel))
        } else {
            (p.dim, None)
        };
        let n = c.text(x, b.y + 1, &label, fg, bg, on);
        c.reg(x, b.y + 1, n, 1, Click::Category(group));
        x += n + 1;
    }
    let (minutes, tokens, sessions) = (b.right() - 3, b.right() - 12, b.right() - 21);
    let sorted = format!("sorted by {}", app.sort.name());
    if x + width(&sorted) <= minutes {
        let n = c.rt(minutes, b.y + 1, &sorted, p.dim, None, false);
        let click = Click::Press(KeyCode::Char('o'));
        c.reg(minutes - n + 1, b.y + 1, n, 1, click);
    }
    let alt = Some(p.panel_alt);
    c.fill(Rect::new(b.x + 1, b.y + 2, b.w - 2, 1), p.panel_alt);
    c.text(b.x + 3, b.y + 2, "impact", p.dim, alt, false);
    c.text(b.x + 11, b.y + 2, "what to change", p.dim, alt, false);
    c.rt(sessions, b.y + 2, "sessions", p.dim, alt, false);
    c.rt(tokens, b.y + 2, "tokens", p.dim, alt, false);
    c.rt(minutes, b.y + 2, "time", p.dim, alt, false);

    let list = app.list();
    if list.is_empty() {
        let text = match (project, app.category) {
            (None, _) if app.report.is_none() => "Reading what is measured so far…".to_owned(),
            (None, _) => "No sessions to look at.".to_owned(),
            (_, None) => "Nothing left to fix here.".to_owned(),
            (_, Some(g)) => {
                let name = category(g, &p).1;
                format!("No {name} findings here. Press f for the next filter.")
            }
        };
        c.text(b.x + 3, b.y + 4, &clip(&text, b.w - 6), p.dim, None, false);
        return;
    }
    let room = ((b.h - 4) / 2).max(1) as usize;
    let selected = app.selected_fix_at();
    let top = scrolled(&app.top.fixes, selected, room, list.len());
    for (i, f) in list.iter().enumerate().skip(top).take(room) {
        let y = b.y + 3 + (i - top) as i32 * 2;
        let (on, open) = (i == selected, f.is_open());
        if on {
            c.selected(Rect::new(b.x + 1, y, b.w - 2, 2), active);
        }
        let (mark, label, fg) = match impact(f.impact, &p) {
            _ if f.is_dismissed() => ("–", "no", p.dim),
            _ if !open => ("✓", "done", p.good),
            impact => impact,
        };
        let label = format!("{mark} {label}");
        c.text(b.x + 3, y, &label, fg, None, label.ends_with("high"));
        let fg = match (open, on) {
            (false, _) => p.dim,
            (_, true) => p.sel_fg,
            _ => p.fg,
        };
        let title = clip(&f.title, sessions - 15 - b.x);
        c.text(b.x + 11, y, &title, fg, None, on);

        let (glyph, _, fg) = category(f.group, &p);
        let mut x = b.x + 11;
        let what = format!("{glyph} {}", rule(f.rule));
        x += c.text(x, y + 1, &what, fg, None, false);
        let how = match (&f.fix.target, f.fix.kind) {
            (_, FixKind::Habit) => " · a habit, no file".to_owned(),
            (Some(target), k) => format!(" · {} in {target}", k.name()),
            (None, k) => format!(" · {}, a task to copy", k.name()),
        };
        let (doubt, doubt_fg) = doubt(f, &p);
        let how = clip(&how, minutes - x - width(doubt) + 1);
        x += c.text(x, y + 1, &how, p.dim, None, false);
        c.text(x, y + 1, doubt, doubt_fg, None, false);

        c.rt(sessions, y, &f.sessions.to_string(), p.dim, None, false);
        // Blank, as a dash says that the harness doesn't record it.
        let share = match f.saving.token_share {
            _ if f.has_no_estimate() => String::new(),
            None => "—".to_owned(),
            Some(s) if s * 100.0 < 0.05 => "·".to_owned(),
            Some(s) => format!("−{:.1}%", s * 100.0),
        };
        c.rt(tokens, y, &share, p.fg, None, false);
        let less = match (f.saving.time_share, f.saving.ms) {
            _ if f.has_no_estimate() => String::new(),
            (None, _) => "—".to_owned(),
            (_, 0) => "·".to_owned(),
            (_, ms) => format!("−{}", time(ms)),
        };
        c.rt(minutes, y, &less, p.fg, None, false);
        c.reg(b.x + 1, y, b.w - 2, 2, Click::Fix(i));
    }
    position(c, b, top, room, list.len());
}

/// The rows of a fix, `w` cells wide.
pub(super) fn changes(diff: &[LineChange], w: i32) -> Vec<DiffRow> {
    let rows = diff.iter().flat_map(|change| match change {
        LineChange::Add(line) => diff_rows('+', line, w),
        LineChange::Remove(line) => diff_rows('−', line, w),
    });
    rows.collect()
}

fn preview(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    c.boxed(b, "Why, and the fix", false);
    let Some(f) = app.selected_fix() else { return };
    let (x, w, last) = (b.x + 3, b.w - 6, b.bottom() - 2);
    // An error can be long; the fix must still show.
    let y = paragraph(c, (x, b.y + 1, w), b.y + 4, &f.why, p.fg) + 1;
    if f.fix.diff.is_empty() {
        paragraph(c, (x, y, w), last, &f.fix.text, p.dim);
    }
    for (row, y) in changes(&f.fix.diff, w).iter().take(5).zip(y..=last) {
        diff_row(c, x, y, w, row);
    }
    let y = b.bottom() - 1;
    c.text(x, y, "enter", p.accent, None, true);
    let what = "shows the sessions behind it and how the saving is worked out";
    c.text(x + 6, y, &clip(what, w - 6), p.dim, None, false);
    c.reg(b.x + 1, b.y + 1, b.w - 2, b.h - 2, Click::OpenFix);
}
