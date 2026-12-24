//! Where the tokens go, by day, project and harness.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};

use super::canvas::{clip, Canvas, Rect};
use super::{percent, strip};
use crate::app::App;
use crate::text::{dollars, tokens};

pub(super) fn draw(c: &mut Canvas, app: &App) {
    strip(c, app);
    let (cols, rows) = (c.cols(), c.rows());
    let half = (cols - 8) / 2;
    days(c, app, Rect::new(3, 6, cols - 6, 14));
    let (y, h) = (21, rows - 25);
    projects(c, app, Rect::new(3, y, half, h));
    harnesses(c, app, Rect::new(5 + half, y, cols - 8 - half, h));
}

fn days(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    let spend = app.spend.as_ref();
    let spent: BTreeMap<NaiveDate, u64> = spend
        .map(|s| s.days.iter().copied().collect())
        .unwrap_or_default();
    let today = app.today();
    let first = spent.keys().next().copied().unwrap_or(today);
    // The window can begin inside a day, which is then one more.
    let first = match app.config.since_days {
        Some(n) => first.min(today - Days::new(u64::from(n) - 1)),
        None => first,
    };
    let n = (today - first).num_days().max(0) as usize + 1;
    let room = ((b.w - 36) / 3).max(1) as usize;
    let each = n.div_ceil(room);
    let title = match each {
        1 => "Weighted tokens a day".to_owned(),
        7 => "Weighted tokens a week".to_owned(),
        each => format!("Weighted tokens every {each} days"),
    };
    c.boxed(b, &title, false);
    let Some(total) = spend.and_then(|s| s.tokens) else {
        let text = if spend.is_some() {
            "No tokens recorded."
        } else {
            "Adding up the tokens…"
        };
        c.text(b.x + 3, b.y + 3, text, p.dim, None, false);
        return;
    };
    let mut bars = vec![0; n.div_ceil(each)];
    for (day, t) in &spent {
        let at = (*day - first).num_days().max(0) as usize / each;
        if let Some(bar) = bars.get_mut(at) {
            *bar += t;
        }
    }
    let most = bars.iter().copied().max().unwrap_or(0).max(1);
    let (x, floor) = (b.x + 10, b.y + 11);
    for (i, t) in bars.iter().enumerate() {
        let at = x + i as i32 * 3;
        c.column(at, floor, *t as f64 / most as f64, 9, 2, p.accent);
        if i % 7 == 0 && at + 5 < b.right() - 22 {
            let label = (first + Days::new((i * each) as u64)).format("%b %d");
            c.text(at - 1, floor + 1, &label.to_string(), p.dim, None, false);
        }
    }
    c.rt(b.x + 7, b.y + 3, &tokens(most), p.dim, None, false);
    c.rt(b.x + 7, floor, "0", p.dim, None, false);
    let x = b.right() - 20;
    c.text(x, b.y + 4, &tokens(total), p.fg, None, true);
    c.text(x, b.y + 5, &app.window(), p.dim, None, false);
    c.text(x, b.y + 7, &tokens(total / n as u64), p.fg, None, true);
    c.text(x, b.y + 8, "a day on average", p.dim, None, false);
}

/// How many rows fit, two lines each, with one kept to say how many more there are.
fn fit(lines: i32, n: usize) -> usize {
    let room = (lines / 2).max(1) as usize;
    if n > room {
        room - 1
    } else {
        n
    }
}

fn more(c: &mut Canvas, b: Rect, shown: usize, n: usize) {
    if n > shown {
        let y = b.y + 2 + shown as i32 * 2;
        let dim = c.p.dim;
        let text = format!("and {} more", n - shown);
        c.text(b.x + 3, y, &text, dim, None, false);
    }
}

fn projects(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    c.boxed(b, "By project", false);
    let Some(spend) = &app.spend else { return };
    let names = app.names();
    let total = spend.tokens.unwrap_or(0).max(1) as f64;
    let shown = fit(b.h - 2, spend.projects.len());
    for (i, project) in spend.projects.iter().take(shown).enumerate() {
        let y = b.y + 2 + i as i32 * 2;
        let last = project.path.rsplit(['/', '\\']).next().unwrap_or("");
        // The report, which has the names, comes a little later.
        let name = names
            .get(project.path.as_str())
            .map_or(last, String::as_str);
        c.text(b.x + 3, y, &clip(name, 18), p.fg, None, false);
        let Some(t) = project.tokens else {
            c.text(b.x + 23, y, "no token data", p.faint, None, false);
            continue;
        };
        let share = t as f64 / total;
        c.bar(b.x + 23, y, share, b.w - 39, p.accent, None);
        c.rt(b.right() - 9, y, &tokens(t), p.fg, None, false);
        c.rt(b.right() - 3, y, &percent(share), p.dim, None, false);
    }
    more(c, b, shown, spend.projects.len());
}

fn harnesses(c: &mut Canvas, app: &App, b: Rect) {
    let p = c.p;
    c.boxed(b, "By harness", false);
    let Some(spend) = &app.spend else { return };
    let total = spend.tokens.unwrap_or(0).max(1) as f64;
    let shown = fit(b.h - 4, spend.harnesses.len());
    for (i, h) in spend.harnesses.iter().take(shown).enumerate() {
        let y = b.y + 2 + i as i32 * 2;
        c.chip(b.x + 3, y, h.harness);
        let name = clip(h.harness.info().name, 13);
        c.text(b.x + 9, y, &name, p.fg, None, false);
        let Some(t) = h.tokens else {
            c.text(b.x + 23, y, "no token data", p.faint, None, false);
            continue;
        };
        let share = t as f64 / total;
        c.bar(b.x + 23, y, share, b.w - 44, p.accent, None);
        c.rt(b.right() - 13, y, &tokens(t), p.fg, None, false);
        let last = match (app.dollars, h.usd) {
            (false, _) => percent(share),
            (true, Some(usd)) => dollars(usd),
            // Paid by subscription, or no known price.
            (true, None) => "—".to_owned(),
        };
        c.rt(b.right() - 3, y, &last, p.dim, None, false);
    }
    more(c, b, shown, spend.harnesses.len());
    let note = if app.dollars {
        "At API prices, not what a subscription costs."
    } else {
        "Dollars hidden. Press $ to show them."
    };
    let note = clip(note, b.w - 6);
    c.text(b.x + 3, b.bottom() - 2, &note, p.dim, None, false);
}
