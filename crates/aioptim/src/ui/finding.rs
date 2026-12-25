//! One finding: the sessions that show it, how its saving is worked out, and its fix.

use aioptim_core::{Finding, FixKind, Verdict};
use ratatui::crossterm::event::KeyCode;

use super::canvas::{clip, width, Canvas, Rect};
use super::{button, category, day, diff_row, doubt, fixes, impact, paragraph, rule};
use crate::app::{App, Click, FixAction};
use crate::text::{dollars, plural, time, tokens};

pub(super) fn draw(c: &mut Canvas, app: &App) {
    let Some(f) = app.selected_fix() else {
        let dim = c.p.dim;
        c.text(6, 4, "Nothing selected.", dim, None, false);
        return;
    };
    let (cols, rows) = (c.cols(), c.rows());
    let left = (cols - 6) * 45 / 100;
    summary(c, app, f);
    evidence(c, app, f, Rect::new(3, 7, left, rows - 23));
    estimate(c, app, f, Rect::new(3, rows - 15, left, 11));
    let x = left + 5;
    fix(c, f, Rect::new(x, 7, cols - 3 - x, rows - 11));
}

fn summary(c: &mut Canvas, app: &App, f: &Finding) {
    let p = c.p;
    let panel = Some(p.panel);
    let right = c.cols() - 7;
    c.fill(Rect::new(3, 2, c.cols() - 6, 4), p.panel);
    c.put(3, 3, '▍', p.accent, panel, false);
    let (label, fg) = match impact(f.impact, &p) {
        _ if f.is_applied() => ("✓ applied".to_owned(), p.good),
        _ if f.is_dismissed() => ("dismissed".to_owned(), p.dim),
        (_, "n/a", fg) => ("impact unknown".to_owned(), fg),
        (_, label, fg) => (format!("{label} impact"), fg),
    };
    let n = c.rt(right, 3, &label, fg, panel, true);
    let title = clip(&f.title, right - 8 - n);
    c.text(6, 3, &title, p.fg, panel, true);

    let mut saved = vec![];
    match f.saving.tokens {
        // The time says it.
        Some(0) if f.saving.ms > 0 => {}
        Some(t) => saved.push(format!("{} tokens", tokens(t))),
        None => saved.push("no token estimate".to_owned()),
    }
    if f.saving.ms > 0 {
        saved.push(time(f.saving.ms));
    }
    let saved = format!("{} {}", saved.join(" · "), app.window());
    let n = c.rt(right, 4, &saved, p.dim, panel, false);
    let (glyph, _, fg) = category(f.group, &p);
    let what = format!("{glyph} {}", rule(f.rule));
    let mut x = 6 + c.text(6, 4, &what, fg, panel, false);
    let project = if f.global {
        "global setup".to_owned()
    } else {
        app.name(&f.project)
    };
    let all = app.selected_project().map_or(0, |p| p.sessions);
    let seen = format!(" · {project} · seen in {} of {all} sessions", f.sessions);
    let (doubt, doubt_fg) = doubt(f, &p);
    let seen = clip(&seen, right - n - 1 - x - width(doubt));
    x += c.text(x, 4, &seen, p.dim, panel, false);
    c.text(x, 4, doubt, doubt_fg, panel, false);
}

fn evidence(c: &mut Canvas, app: &App, f: &Finding, b: Rect) {
    let p = c.p;
    c.boxed(b, "Evidence", false);
    let (x, w, last) = (b.x + 3, b.w - 6, b.bottom() - 1);
    let more = f.sessions.saturating_sub(f.evidence.len() as u32);
    // The sessions keep their room when the reason is long.
    let rows = f.evidence.len() as i32 + if more > 0 { 2 } else { 0 };
    let until = last - rows - 1;
    let mut y = paragraph(c, (x, b.y + 2, w), until, &f.why, p.fg);
    let said = match (&f.retro, f.possible) {
        (Some(Verdict::Confirmed { why }), _) => {
            Some((format!("Confirmed by the retro: {why}"), p.info))
        }
        (Some(Verdict::Dismissed { why }), _) => {
            Some((format!("Dismissed by the retro: {why}"), p.info))
        }
        (_, Some(why)) => Some((format!("Possible: {why}"), p.warn)),
        _ => None,
    };
    if let Some((why, fg)) = said {
        y = paragraph(c, (x, y, w), until, &why, fg);
    }
    y += 1;
    for e in &f.evidence {
        if y > last {
            return;
        }
        c.text(x, y, &day(e.date), p.dim, None, false);
        c.chip(x + 8, y, e.harness);
        let label = clip(&e.label, w / 2);
        let n = c.rt(b.right() - 3, y, &label, p.warn, None, false);
        let title = clip(e.title.as_deref().unwrap_or("no title"), w - 16 - n);
        c.text(x + 15, y, &title, p.fg, None, false);
        y += 1;
    }
    if more > 0 {
        let text = if f.evidence.is_empty() {
            format!("{} {}", plural(more, "session"), app.window())
        } else {
            format!("and {}", plural(more, "more session"))
        };
        c.text(x, (y + 1).min(last), &text, p.dim, None, false);
    }
}

fn estimate(c: &mut Canvas, app: &App, f: &Finding, b: Rect) {
    let p = c.p;
    c.boxed(b, "How the saving is worked out", false);
    let (x, w, right) = (b.x + 3, b.w - 6, b.right() - 3);
    let mut y = b.y + 2;
    let saving = &f.saving;
    if f.has_no_estimate() {
        let why = "The retro counted no saving for this one, so there is no estimate.";
        y = paragraph(c, (x, y, w), b.bottom() - 1, why, p.dim) + 1;
        let cost = load(f.fix.always_loaded);
        c.rt(right, y, &cost, p.dim, None, false);
        c.text(x, y, "Always-loaded cost of the fix", p.dim, None, false);
        return;
    }
    if saving.tokens.is_none() && saving.time_share.is_none() {
        let why = "These sessions record no token counts or times, so there is no estimate. The \
                   finding is ranked by how often it happens.";
        paragraph(c, (x, y, w), b.bottom() - 1, why, p.dim);
        return;
    }
    let unknown = || "—".to_owned();
    let share = saving.token_share.map(|s| format!("{:.1}%", s * 100.0));
    let rows = [
        (
            "Tokens avoided, weighted by price",
            saving.tokens.map_or_else(unknown, tokens),
        ),
        (
            if f.global {
                "Share of all your tokens"
            } else {
                "Share of this project's tokens"
            },
            share.unwrap_or_else(unknown),
        ),
        (
            "Active time avoided",
            match (saving.time_share, saving.ms) {
                (None, _) => unknown(),
                (_, 0) => "none".to_owned(),
                (_, ms) => time(ms),
            },
        ),
        ("Always-loaded cost of the fix", load(f.fix.always_loaded)),
    ];
    for (label, value) in rows {
        let n = c.rt(right, y, &value, p.dim, None, false);
        c.text(x, y, &clip(label, w - n - 1), p.dim, None, false);
        y += 1;
    }
    y += 1;
    let (label, value, on) = match (app.dollars, saving.usd) {
        (false, _) => ("Dollars hidden", String::new(), false),
        (true, Some(usd)) if usd < 0.005 => ("At API prices", "under $0.01".to_owned(), false),
        (true, Some(usd)) => ("At API prices", format!("about {}", dollars(usd)), true),
        // Paid by subscription, or no known price.
        (true, None) => ("At API prices", unknown(), false),
    };
    let fg = if on { p.fg } else { p.dim };
    c.text(x, y, label, fg, None, on);
    c.rt(right, y, &value, fg, None, on);
    let note = "An estimate. Before/after shows the real effect.";
    c.text(x, y + 1, &clip(note, w), p.dim, None, false);
}

/// `+27 tokens a session`.
pub(super) fn load(always: i64) -> String {
    match always {
        0 => "none".to_owned(),
        n if n > 0 => format!("+{n} tokens a session"),
        n => format!("−{} tokens a session", -n),
    }
}

fn fix(c: &mut Canvas, f: &Finding, b: Rect) {
    let p = c.p;
    let fix = &f.fix;
    let by_hand = fix.brief.is_some();
    let title = match (&fix.target, fix.kind) {
        (_, FixKind::Habit) => "The fix · a habit".to_owned(),
        (Some(target), _) => format!("The fix · {target}"),
        (None, _) => "The fix · a task to copy".to_owned(),
    };
    c.boxed(b, &title, true);
    let (x, w) = (b.x + 3, b.w - 6);
    let buttons = b.bottom() - 2;
    let last = buttons - 2;
    let mut y = paragraph(c, (x, b.y + 2, w), last, &fix.text, p.fg) + 1;
    if !fix.diff.is_empty() {
        // What follows the diff takes up to six lines.
        let room = (last - y - 6).max(1) as usize;
        let rows = fixes::changes(&fix.diff, w);
        for row in rows.iter().take(room) {
            diff_row(c, x, y, w, row);
            y += 1;
        }
        let more = rows.len().saturating_sub(room);
        if more > 0 {
            let text = format!("and {}", plural(more as u32, "more line"));
            c.text(x, y, &text, p.dim, None, false);
            y += 1;
        }
        y += 1;
    }
    let why = match fix.kind {
        _ if by_hand => {
            "aioptim can't write this change itself. Copy it as a task, and paste it into a \
             session of the project."
        }
        FixKind::Pointer => "A pointer, not the content: the agent reads it only when needed.",
        FixKind::Rule => "One line that says what to do. No check could catch this.",
        FixKind::Check => "A check instead of a rule: it costs no tokens and cannot be ignored.",
        FixKind::Config => "Changes a harness setting, not your project's code.",
        FixKind::Skill => "A skill: only its description is always loaded.",
        FixKind::Habit => "There is no file to change.",
    };
    y = paragraph(c, (x, y, w), last, why, p.dim);
    if fix.global && fix.kind != FixKind::Habit {
        let text = "This file is global: it affects every project.";
        y = paragraph(c, (x, y + 1, w), last, text, p.warn);
    }
    if let Some(before) = f.applied.as_ref().filter(|a| a.failed()) {
        let text = format!(
            "The fix applied on {} did not help, so this one is stronger.",
            day(before.applied)
        );
        paragraph(c, (x, y + 1, w), last, &text, p.warn);
    }

    let press = |k| Click::Press(KeyCode::Char(k));
    let x = match FixAction::of(f) {
        Some(FixAction::Undo) => {
            button(c, x, buttons, "u undo", false, press('u'));
            return;
        }
        Some(FixAction::MarkDone) => button(c, x, buttons, "a mark as done", true, press('a')),
        Some(FixAction::Apply) => button(c, x, buttons, "a apply…", true, press('a')),
        None => x,
    };
    let label = if by_hand { "c copy the task" } else { "c copy" };
    let x = button(c, x, buttons, label, by_hand, press('c'));
    button(c, x, buttons, "i ignore", false, press('i'));
}
