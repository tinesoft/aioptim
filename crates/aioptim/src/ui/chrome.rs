//! The header, the key hints, the status line and the toast.

use ratatui::crossterm::event::KeyCode;

use aioptim_core::FixKind;

use super::canvas::{clip, width, Canvas, Rect};
use crate::app::{App, Change, Click, Modal, Toast, Tone, View};
use crate::text::plural;

const TABS: [(&str, char, View); 4] = [
    ("1 Fixes", '1', View::Fixes),
    ("2 Spend", '2', View::Spend),
    ("3 Sessions", '3', View::Sessions),
    ("4 Before/after", '4', View::Results),
];

pub(super) fn header(c: &mut Canvas, app: &App) {
    let p = c.p;
    let bg = Some(p.header_bg);
    let cols = c.cols();
    c.fill(Rect::new(0, 0, cols, 1), p.header_bg);
    c.text(3, 0, "▁▃▆", p.accent, bg, true);
    c.text(7, 0, "aioptim", p.accent, bg, true);
    c.text(15, 0, "›", p.faint, bg, false);
    let x = 17 + c.text(17, 0, env!("CARGO_PKG_VERSION"), p.dim, bg, false) + 2;

    let tabs = cols - 64;
    let reading = app.scan.progress.filter(|s| !app.scan.done && s.total > 0);
    let (about, fg) = match (reading, &app.report) {
        (Some(s), _) => (format!("▸ reading {} of {} files", s.done, s.total), p.warn),
        (None, Some(report)) => {
            let sessions = report.global.as_ref().map_or(0, |g| g.sessions);
            let projects = report.projects.len() as u32;
            let (sessions, projects) = (plural(sessions, "session"), plural(projects, "project"));
            (format!("{sessions} · {projects} · {}", app.last()), p.dim)
        }
        (None, None) => (String::new(), p.dim),
    };
    c.text(x, 0, &clip(&about, tabs - x - 2), fg, bg, false);

    let mut x = tabs;
    for (label, key, view) in TABS {
        let on = app.view == view || (app.view == View::Finding && view == View::Fixes);
        let (fg, bg) = if on {
            (p.accent, p.sel)
        } else {
            (p.dim, p.header_bg)
        };
        let n = c.text(x, 0, &format!(" {label} "), fg, Some(bg), on);
        c.reg(x, 0, n, 1, Click::Press(KeyCode::Char(key)));
        x += n + 1;
    }
    let accent = app.config.accent.name();
    let x = cols - 5 - width(accent);
    c.text(x, 0, "◆", p.accent, bg, false);
    c.text(x + 2, 0, accent, p.dim, bg, false);
    c.reg(x, 0, width(accent) + 2, 1, Click::Press(KeyCode::Char('A')));
}

/// A key, what it does, and the key a click presses.
type Hint = (&'static str, &'static str, Option<KeyCode>);

fn left_hints(app: &App) -> Vec<Hint> {
    let key = |k| Some(KeyCode::Char(k));
    let (enter, esc) = (Some(KeyCode::Enter), Some(KeyCode::Esc));
    let mv: Hint = ("↑↓", "move", None);
    let view: Hint = ("1–4", "view", None);
    match app.modal {
        Some(Modal::Screens(_)) => {
            return vec![
                ("↑↓", "pick", None),
                ("enter", "open", enter),
                ("esc", "close", esc),
            ]
        }
        Some(Modal::Prices) => return vec![("enter", "download", enter), ("esc", "cancel", esc)],
        Some(Modal::Quit) => return vec![("q", "quit", key('q')), ("esc", "stay", esc)],
        Some(Modal::Help) => return vec![("esc", "close", esc)],
        Some(Modal::Change) => {
            let mut keys = vec![("↑↓", "scroll", None)];
            if matches!(app.change, Some(Change::Undo(_))) {
                keys.push(("enter", "undo", enter));
            } else {
                keys.extend([("enter", "apply", enter), ("c", "copy", key('c'))]);
            }
            keys.push(("esc", "cancel", esc));
            return keys;
        }
        Some(Modal::Retro) => {
            return match &app.retro {
                Some(asked) if asked.running() => vec![("esc", "stop", esc)],
                _ => vec![
                    ("←→", "runner", None),
                    ("enter", "run", enter),
                    ("esc", "cancel", esc),
                ],
            }
        }
        Some(Modal::Report(_)) => {
            return vec![
                ("↑↓", "format", None),
                ("enter", "write", enter),
                ("esc", "cancel", esc),
            ]
        }
        None => {}
    }
    // What `a` or `u` does to the selected fix; nothing when aioptim can't write it.
    let act: Option<Hint> = app.selected_fix().and_then(|f| {
        Some(match f.fix.kind {
            _ if f.is_applied() => ("u", "undo", key('u')),
            _ if f.is_dismissed() => return None,
            FixKind::Habit => ("a", "mark done", key('a')),
            _ if super::can_apply(f) => ("a", "apply", key('a')),
            _ => return None,
        })
    });
    match app.view {
        View::Splash => vec![],
        View::Fixes => {
            let mut keys = vec![mv, ("tab", "projects", Some(KeyCode::Tab))];
            keys.push(("enter", "open", enter));
            keys.extend(act);
            keys.push(("c", "copy", key('c')));
            keys.push(("f", "filter", key('f')));
            keys.push(("o", "sort", key('o')));
            keys.push(("r", "retro", key('r')));
            keys
        }
        View::Finding => {
            let mut keys: Vec<Hint> = act.into_iter().collect();
            keys.push(("c", "copy", key('c')));
            keys.push(("i", "ignore", key('i')));
            keys.push(("n/N", "next / previous", key('n')));
            keys.push(("esc", "back", esc));
            keys
        }
        View::Spend => {
            let dollars = if app.dollars {
                "dollars on"
            } else {
                "dollars off"
            };
            vec![("$", dollars, key('$')), view, ("x", "report", key('x'))]
        }
        View::Sessions => vec![mv, ("enter", "open its top fix", enter), view],
        View::Results if app.applied.is_empty() => vec![view],
        View::Results => vec![mv, ("u", "undo the fix", key('u')), view],
        View::Sources => vec![mv, ("esc", "back", esc)],
        View::Settings => vec![mv, ("←→", "change", None), ("esc", "back", esc)],
    }
}

pub(super) fn hints(c: &mut Canvas, app: &App) {
    let p = c.p;
    let (cols, y) = (c.cols(), c.rows() - 3);
    let mut x = 3;
    for (i, (k, what, press)) in left_hints(app).into_iter().enumerate() {
        if i > 0 {
            x += c.text(x, y, " · ", p.faint, None, false);
        }
        let from = x;
        x += c.text(x, y, k, p.accent, None, true) + 1;
        x += c.text(x, y, what, p.dim, None, false);
        if let Some(press) = press {
            c.reg(from, y, x - from, 1, Click::Press(press));
        }
    }
    if app.modal.is_some() {
        return;
    }
    let mut right = cols - 3;
    for (k, what) in [
        ('?', "help"),
        ('s', "settings"),
        ('S', "sources"),
        ('`', "screens"),
    ] {
        let n = width(what) + 2;
        right -= n;
        if right <= x + 1 {
            break; // no room beside the keys of this view
        }
        c.put(right, y, k, p.accent, None, true);
        c.text(right + 2, y, what, p.dim, None, false);
        c.reg(right, y, n, 1, Click::Press(KeyCode::Char(k)));
        right -= 2;
    }
}

pub(super) fn status(c: &mut Canvas, app: &App) {
    let p = c.p;
    let bg = Some(p.panel);
    let (cols, y) = (c.cols(), c.rows() - 1);
    c.fill(Rect::new(0, y, cols, 1), p.panel);
    let mut items = vec![];
    if app.report.is_some() {
        let open = app.open_findings().count();
        let what = ["open finding", "open findings"][usize::from(open != 1)];
        items.push(("▲", open.to_string(), what));
    }
    if !app.sources.is_empty() {
        let applied = app.applied.len();
        let what = ["fix applied", "fixes applied"][usize::from(applied != 1)];
        items.push(("✓", applied.to_string(), what));
        let found = app.sources.iter().filter(|s| !s.stores.is_empty()).count();
        let found = format!("{found}/{}", app.sources.len());
        items.push(("◉", found, "harnesses found"));
    }
    let mut x = 3;
    for (glyph, n, what) in items {
        x += c.text(x, y, glyph, p.accent, bg, false) + 1;
        x += c.text(x, y, &n, p.fg, bg, true) + 1;
        x += c.text(x, y, what, p.dim, bg, false) + 3;
    }
    let long = "secrets hidden · offline · session stores are never changed";
    // Not offline while a retro runs.
    let running = app.retro.as_ref().is_some_and(|a| a.running());
    let promise = if running {
        "secrets hidden · a retro is running"
    } else if x + width(long) < cols - 4 {
        long
    } else {
        "secrets hidden · offline"
    };
    c.rt(cols - 4, y, promise, p.dim, bg, false);
}

pub(super) fn toast(c: &mut Canvas, toast: &Toast) {
    let p = c.p;
    let (cols, rows) = (c.cols(), c.rows());
    let text = clip(&toast.text, cols - 12);
    let w = width(&text) + 6;
    let r = Rect::new(cols - 3 - w, rows - 7, w, 3);
    c.fill(r, p.panel_alt);
    c.boxed(r, "", true);
    let fg = match toast.tone {
        Tone::Good => p.good,
        Tone::Info => p.info,
        Tone::Warn => p.warn,
    };
    c.text(r.x + 3, r.y + 1, &text, fg, Some(p.panel_alt), false);
}
