//! The sessions that wasted the most, and what happened in the selected one.

use aioptim_core::Activity;
use ratatui::style::Color;

use super::canvas::{clip, Canvas, Rect};
use super::{category, day, percent, position, rule, scrolled, strip};
use crate::app::{App, Click};
use crate::text::tokens;

pub(super) fn draw(c: &mut Canvas, app: &App) {
    strip(c, app);
    let (cols, rows) = (c.cols(), c.rows());
    list(c, app, Rect::new(3, 6, cols - 6, 14));
    detail(c, app, Rect::new(3, 21, cols - 6, rows - 25));
}

fn title(title: Option<&str>) -> &str {
    title.unwrap_or("no title")
}

/// Only calls whose tokens are recorded are counted.
fn calls(n: u64) -> String {
    match n {
        0 => "—".to_owned(),
        n => n.to_string(),
    }
}

fn list(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    c.boxed(b, "Sessions with the most avoidable work", true);
    let alt = Some(p.panel_alt);
    c.fill(Rect::new(b.x + 1, b.y + 1, b.w - 2, 1), p.panel_alt);
    let r = b.right();
    let (turns, spent, bar, share) = (r - 44, r - 32, r - 27, r - 2);
    for (x, label) in [(6, "date"), (22, "project"), (40, "session")] {
        c.text(x, b.y + 1, label, p.dim, alt, false);
    }
    for (x, label) in [(turns, "turns"), (spent, "tokens"), (share, "avoidable")] {
        c.rt(x, b.y + 1, label, p.dim, alt, false);
    }
    let all = app.sessions.as_deref().unwrap_or_default();
    if all.is_empty() {
        let text = match app.sessions {
            Some(_) => "No session with avoidable work.",
            None => "Looking for the sessions that wasted the most…",
        };
        c.text(6, b.y + 3, text, p.dim, None, false);
        return;
    }
    let names = app.names();
    let room = (b.h - 6).max(1) as usize;
    let top = scrolled(&app.top.sessions, app.session, room, all.len());
    for (i, s) in all.iter().enumerate().skip(top).take(room) {
        let y = b.y + 3 + (i - top) as i32;
        let on = i == app.session;
        if on {
            c.selected(Rect::new(b.x + 1, y, b.w - 2, 1), true);
        }
        c.text(6, y, &day(s.date), p.dim, None, false);
        c.chip(14, y, s.harness);
        let project = names.get(s.project.as_str()).map_or("", String::as_str);
        c.text(22, y, &clip(project, 17), p.fg, None, false);
        let fg = match (&s.title, on) {
            (None, _) => p.faint,
            (_, true) => p.sel_fg,
            _ => p.fg,
        };
        let text = clip(title(s.title.as_deref()), turns - 47);
        c.text(40, y, &text, fg, None, on);
        c.rt(turns, y, &calls(s.calls), p.dim, None, false);
        let used = s.tokens.map_or("—".to_owned(), tokens);
        c.rt(spent, y, &used, p.fg, None, false);
        if let Some(v) = s.avoidable {
            c.bar(bar, y, v, 18, p.warn, None);
        }
        let v = s.avoidable.map_or("—".to_owned(), percent);
        c.rt(share, y, &v, p.fg, None, false);
        c.reg(b.x + 1, y, b.w - 2, 1, Click::Session(i));
    }
    position(c, b, top, room, all.len());
}

const STEPS: [(Activity, &str); 7] = [
    (Activity::Search, "search"),
    (Activity::Read, "read"),
    (Activity::Edit, "edit"),
    (Activity::Failed, "failed"),
    (Activity::Test, "test"),
    (Activity::Other, "other"),
    (Activity::Idle, "idle"),
];

fn detail(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    let Some(s) = app.selected_session() else {
        c.boxed(b, "", false);
        return;
    };
    let heading = [
        title(s.title.as_deref()).to_owned(),
        app.name(&s.project),
        day(s.date),
    ];
    c.boxed(b, &heading.join(" · "), false);
    let end = b.right() - 3;
    c.text(6, b.y + 2, "start", p.dim, None, false);
    let turns = format!("{} turns", calls(s.calls));
    c.rt(end, b.y + 2, &turns, p.dim, None, false);
    let colour = |a: Activity| -> Color {
        match a {
            Activity::Search => p.info,
            Activity::Read => p.dim,
            Activity::Edit => p.good,
            Activity::Failed => p.bad,
            Activity::Test => p.accent,
            Activity::Other => p.faint,
            Activity::Idle => p.border,
        }
    };
    let n = s.steps.len();
    if n == 0 {
        let text = "What happened is not known: the harness has deleted this session, or it ran \
                    no tool.";
        c.text(6, b.y + 3, &clip(text, b.w - 6), p.dim, None, false);
    } else {
        for x in 6..=end {
            let at = (x - 6) as usize * n / (end - 5) as usize;
            let fg = colour(s.steps[at]);
            c.put(x, b.y + 3, '█', fg, None, false);
            c.put(x, b.y + 4, '█', fg, None, false);
        }
        let mut x = 6;
        for (activity, name) in STEPS {
            let count = s.steps.iter().filter(|a| **a == activity).count();
            if count > 0 {
                c.put(x, b.y + 6, '█', colour(activity), None, false);
                let text = format!("{name} {}", percent(count as f64 / n as f64));
                x += 2 + c.text(x + 2, b.y + 6, &text, p.dim, None, false) + 4;
            }
        }
    }
    c.text(6, b.y + 8, "What to fix", p.fg, None, true);
    let room = (b.bottom() - b.y - 9).max(0) as usize;
    let found = s.findings.iter().filter_map(|id| app.finding(id));
    for (i, f) in found.take(room).enumerate() {
        let y = b.y + 9 + i as i32;
        let (glyph, _, fg) = category(f.group, &p);
        c.text(6, y, glyph, fg, None, false);
        let n = c.text(8, y, &clip(&f.title, b.w - 40), p.fg, None, false);
        let mut about = rule(f.rule);
        if f.is_applied() {
            about.push_str(" · applied");
        } else if f.is_dismissed() {
            about.push_str(" · dismissed by the retro");
        }
        c.text(10 + n, y, &about, p.dim, None, false);
        c.reg(6, y, n + 2, 1, Click::Finding(f.id.clone()));
    }
}
