//! The modals: centred over the screen, which they dim. A click outside closes them.

use aioptim_core::{DiffLine, FileChange, FileDiff, LaterEdits};
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;

use super::canvas::{clip, Canvas, Rect};
use super::{button, diff_row, diff_rows, finding, paragraph, DiffRow};
use crate::app::{App, Change, Click, Modal, SCREENS};
use crate::text::plural;

pub(super) fn draw(c: &mut Canvas, app: &App, modal: Modal) {
    match modal {
        Modal::Help => help(c),
        Modal::Quit => quit(c),
        Modal::Screens(at) => screens(c, at),
        Modal::Prices => prices(c, app),
        Modal::Change => {
            if let Some(change) = &app.change {
                confirm(c, app, change);
            }
        }
    }
}

fn open(c: &mut Canvas, w: i32, h: i32, title: &str) -> Rect {
    let p = c.p;
    let (cols, rows) = (c.cols(), c.rows());
    let hints = rows - 3;
    let b = Rect::new((cols - w) / 2, ((rows - h) / 2 - 1).max(0), w, h);
    c.behind_modal(hints);
    c.reg(0, 0, cols, hints, Click::CloseModal);
    c.reg(b.x, b.y, b.w, b.h, Click::Nothing);
    c.fill(b, p.panel);
    c.boxed(b, title, true);
    b
}

const ESC: Click = Click::Press(KeyCode::Esc);
const ENTER: Click = Click::Press(KeyCode::Enter);

type Keys = &'static [(&'static str, &'static str)];

// Ticket 06 adds `r` and `x` to ACT, and `aioptim retro` to COMMANDS.
const MOVE: Keys = &[
    ("↑↓ j k", "move"),
    ("tab", "projects or fixes"),
    ("enter", "open"),
    ("esc", "back"),
    ("1–4", "change view"),
    ("n N", "next, previous finding"),
];
const ACT: Keys = &[
    ("a", "apply a fix, after its diff"),
    ("c", "copy a fix"),
    ("i", "ignore a finding"),
    ("u", "undo an applied fix"),
];
const LOOK: Keys = &[
    ("f", "filter by kind"),
    ("o", "sort"),
    ("$", "show or hide dollars"),
    ("t A", "theme, accent"),
    ("S s", "sources, settings"),
    ("` q", "all screens, quit"),
];
const COMMANDS: &[&str] = &[
    "aioptim findings --project .",
    "aioptim findings --json --since 90d",
    "aioptim fix <finding>",
    "aioptim prices update",
];

fn help(c: &mut Canvas) {
    let b = open(c, 92, 26, "Keys");
    let p = c.p;
    let mut group = |x: i32, y: i32, title: &str, keys: Keys| {
        c.text(x, y, title, p.fg, None, true);
        for (i, (key, what)) in keys.iter().enumerate() {
            let y = y + 2 + i as i32;
            c.text(x, y, key, p.accent, None, true);
            c.text(x + 9, y, what, p.dim, None, false);
        }
    };
    group(b.x + 4, b.y + 2, "Move", MOVE);
    group(b.x + 47, b.y + 2, "Act", ACT);
    group(b.x + 4, b.y + 12, "Look", LOOK);
    let x = b.x + 47;
    c.text(x, b.y + 12, "Same thing, headless", p.fg, None, true);
    for (i, line) in COMMANDS.iter().enumerate() {
        c.text(x, b.y + 14 + i as i32, line, p.accent, None, false);
    }
    let note = "Every row, tab and button can be clicked too.";
    c.text(b.x + 4, b.y + 22, note, p.dim, None, false);
}

fn quit(c: &mut Canvas) {
    let b = open(c, 44, 8, "Quit?");
    let fg = c.p.fg;
    c.text(b.x + 4, b.y + 2, "Leave AI Optimizer?", fg, None, false);
    let q = Click::Press(KeyCode::Char('q'));
    let next = button(c, b.x + 4, b.y + 5, "q quit", true, q);
    button(c, next, b.y + 5, "esc stay", false, ESC);
}

fn screens(c: &mut Canvas, at: usize) {
    let b = open(c, 48, SCREENS.len() as i32 + 6, "Screens");
    let p = c.p;
    for (i, (name, _)) in SCREENS.iter().enumerate() {
        let y = b.y + 3 + i as i32;
        let on = i == at;
        if on {
            c.fill(Rect::new(b.x + 2, y, b.w - 4, 1), p.sel);
        }
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(b.x + 4, y, name, fg, None, on);
        c.reg(b.x + 2, y, b.w - 4, 1, Click::Screen(i));
    }
}

fn prices(c: &mut Canvas, app: &App) {
    let b = open(c, 76, 12, "Update the prices?");
    let p = c.p;
    let (x, w) = (b.x + 4, b.w - 8);
    let have = format!("Your prices are dated {}.", app.prices_date);
    c.text(x, b.y + 2, &have, p.fg, None, false);
    let what = format!(
        "This downloads one price file from {}. Nothing about you or your sessions is sent.",
        crate::prices_url(&app.env)
    );
    paragraph(c, (x, b.y + 4, w), b.y + 7, &what, p.dim);
    let next = button(c, x, b.y + 9, "enter download", true, ENTER);
    button(c, next, b.y + 9, "esc cancel", false, ESC);
}

/// A line of the full diff: a file's name, or a line of it.
enum Row {
    Name(String, Color),
    Line(DiffRow),
    Blank,
}

/// Nothing of a line is cut: this is what the user says yes to.
fn rows(files: &[FileDiff], w: i32, c: &Canvas) -> Vec<Row> {
    let p = c.p;
    let mut out = vec![];
    for file in files {
        if !out.is_empty() {
            out.push(Row::Blank);
        }
        // The first name stands above the diff already when there is only one.
        if files.len() > 1 {
            let how = match file.change {
                FileChange::Create => " · new file",
                FileChange::Edit => "",
                FileChange::Delete => " · deleted",
            };
            out.push(Row::Name(format!("{}{how}", file.name), p.fg));
        }
        let lines = file.lines.iter().flat_map(|line| match line {
            DiffLine::Same(line) => diff_rows(' ', line, w),
            DiffLine::Add(line) => diff_rows('+', line, w),
            DiffLine::Remove(line) => diff_rows('−', line, w),
            DiffLine::Skip => diff_rows('⋯', "", w),
        });
        out.extend(lines.map(Row::Line));
    }
    out
}

/// The full diff, what it costs, and the question.
fn confirm(c: &mut Canvas, app: &App, change: &Change) {
    let (files, global) = match change {
        Change::Apply(p) => (&p.files, p.global),
        Change::Undo(p) => (&p.files, p.global),
    };
    let (question, title, yes) = match change {
        Change::Apply(p) => ("Apply this fix?", &p.title, "enter apply"),
        Change::Undo(p) => ("Undo this fix?", &p.title, "enter undo"),
    };
    let p = c.p;
    let (width, side) = (92, 4);
    let lines = rows(files, width - 2 * side, c);
    let writes = match files.as_slice() {
        [] => "nothing".to_owned(),
        files => plural(files.len() as u32, "file"),
    };
    let mut facts: Vec<(&str, String, Color)> = vec![("Writes", writes, p.fg)];
    match change {
        Change::Apply(preview) => {
            let cost = finding::load(preview.always_loaded);
            let backup = "kept in the aioptim data folder, u to undo".to_owned();
            facts.push(("Always-loaded cost", cost, p.fg));
            facts.push(("Backup", backup, p.fg));
        }
        Change::Undo(_) => {
            let lost = files.iter().any(|f| f.later_edits == LaterEdits::Lost);
            let kept = files.iter().any(|f| f.later_edits == LaterEdits::Kept);
            let (text, fg) = match (lost, kept) {
                (true, _) => (
                    "some are on the same lines, and are lost: see the diff",
                    p.warn,
                ),
                (_, true) => ("your edits since the fix are kept", p.fg),
                _ => ("there are none since the fix", p.fg),
            };
            if !files.is_empty() {
                facts.push(("Your own edits", text.to_owned(), fg));
            }
        }
    }
    facts.push(("Git", "nothing is committed".to_owned(), p.fg));
    if global {
        let text = "this is your global setup: it affects every project";
        facts.push(("Global", text.to_owned(), p.warn));
    }

    // The design's 24 rows, or more when the diff needs them and there is room.
    let around = 12 + facts.len() as i32;
    let most = c.rows() - 5;
    let h = (around + lines.len() as i32).clamp(24.min(most), most);
    let b = open(c, width, h, question);
    let (x, w) = (b.x + side, b.w - 2 * side);
    c.text(x, b.y + 2, &clip(title, w), p.fg, None, true);
    let target = match files.as_slice() {
        [] => "a habit, or files that are back as they were".to_owned(),
        [file] => {
            let new = match file.change {
                FileChange::Create => " · new file",
                FileChange::Edit => "",
                FileChange::Delete => " · deleted",
            };
            format!("{}{new}", app.env.tilde(&file.path))
        }
        files => plural(files.len() as u32, "file"),
    };
    c.text(x, b.y + 3, &clip(&target, w), p.dim, None, false);

    let room = (h - around).max(1) as usize;
    let top = app.diff_top.get().min(lines.len().saturating_sub(room));
    app.diff_top.set(top);
    for (i, row) in lines.iter().skip(top).take(room).enumerate() {
        let y = b.y + 5 + i as i32;
        match row {
            Row::Name(name, fg) => {
                c.text(x, y, &clip(name, w), *fg, None, true);
            }
            Row::Line(row) => diff_row(c, x, y, w, row),
            Row::Blank => {}
        }
    }
    if lines.len() > room {
        let shown = format!("↑↓ lines {}–{} of {}", top + 1, top + room, lines.len());
        c.text(x, b.y + 5 + room as i32, &shown, p.info, None, false);
    }
    let from = b.bottom() - 5 - facts.len() as i32;
    for ((label, text, fg), y) in facts.into_iter().zip(from..) {
        c.text(x, y, label, p.dim, None, false);
        c.text(x + 22, y, &clip(&text, w - 22), fg, None, false);
    }
    let note = match change {
        Change::Apply(_) => {
            "If the file changes before you confirm, this stops and shows a new diff."
        }
        Change::Undo(_) => "If the file changes before you confirm, this stops and writes nothing.",
    };
    c.text(x, b.bottom() - 4, note, p.dim, None, false);
    let mut next = button(c, x, b.bottom() - 2, yes, true, ENTER);
    if matches!(change, Change::Apply(_)) {
        let copy = Click::Press(KeyCode::Char('c'));
        next = button(c, next, b.bottom() - 2, "c copy", false, copy);
    }
    button(c, next, b.bottom() - 2, "esc cancel", false, ESC);
}
