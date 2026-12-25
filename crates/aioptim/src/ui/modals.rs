//! The modals: centred over the screen, which they dim. A click outside closes them.

use aioptim_core::{DiffLine, FileChange, FileDiff, LaterEdits};
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;

use super::canvas::{clip, Canvas, Rect};
use super::{button, diff_row, diff_rows, finding, paragraph, DiffRow};
use crate::app::{App, Asked, Change, Click, Modal};
use crate::report::Format;
use crate::runner;
use crate::text::{dollars, plural, tokens};

pub(super) fn draw(c: &mut Canvas, app: &App, modal: Modal) {
    match modal {
        Modal::Help => help(c),
        Modal::Quit => quit(c),
        Modal::Commands => commands(c, app),
        Modal::Prices => prices(c, app),
        Modal::Retro => {
            if let Some(asked) = &app.retro {
                retro(c, app, asked);
            }
        }
        Modal::Report(at) => report(c, app, at),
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
    ("r", "LLM retro for this project"),
    ("x", "export a report"),
];
const LOOK: Keys = &[
    ("f", "filter by kind"),
    ("o", "sort"),
    ("$", "show or hide dollars"),
    ("t A", "theme, accent"),
    ("S s", "sources, settings"),
    (": q", "commands, quit"),
];
const COMMANDS: &[&str] = &[
    "aioptim findings --project .",
    "aioptim findings --json --since 90d",
    "aioptim fix <finding>",
    "aioptim retro . --with codex",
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

fn commands(c: &mut Canvas, app: &App) {
    // At the smallest size, 100×30, every command still has its row.
    let h = (c.rows() - 3).min(28);
    let b = open(c, 66, h, "Command palette");
    let p = c.p;
    let (x, right) = (b.x + 3, b.right() - 3);
    let commands = app.commands();
    let picked = app.picked_command(&commands);

    c.put(x, b.y + 2, '›', p.accent, None, true);
    let query = &app.search.query;
    if query.is_empty() {
        c.text(x + 2, b.y + 2, "type to filter…", p.faint, None, false);
    } else {
        let n = c.text(x + 2, b.y + 2, &clip(query, 40), p.fg, None, true);
        c.put(x + 2 + n, b.y + 2, ' ', p.fg, Some(p.accent), false);
    }
    let count = plural(commands.len() as u32, "command");
    c.rt(right, b.y + 2, &count, p.faint, None, false);
    c.text(b.x + 2, b.y + 3, &"─".repeat(62), p.border, None, false);

    if commands.is_empty() {
        c.text(x, b.y + 4, "no command matches", p.dim, None, false);
    }
    for (i, (label, command)) in commands.into_iter().enumerate() {
        let row = Rect::new(b.x + 1, b.y + 4 + i as i32, b.w - 2, 1);
        let on = Some(i) == picked;
        if on {
            c.selected(row, true);
        }
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(x, row.y, label, fg, None, on);
        c.rt(right, row.y, &command.key(), p.accent, None, true);
        c.reg(row.x, row.y, row.w, 1, Click::Command(command));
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

fn retro(c: &mut Canvas, app: &App, asked: &Asked) {
    let b = open(c, 84, 26, "Run an LLM retro?");
    let p = c.p;
    let (x, w) = (b.x + 4, b.w - 8);
    let value = x + 18;
    let room = b.right() - 3 - value;
    let label = |c: &mut Canvas, y: i32, text: &str| {
        c.text(x, b.y + y, text, p.dim, None, false);
    };
    label(c, 2, "Project");
    let name = clip(&app.name(&asked.project), room);
    c.text(value, b.y + 2, &name, p.fg, None, true);
    label(c, 4, "Run with");
    let mut at = value;
    for (i, h) in asked.runners.iter().enumerate() {
        let on = i == asked.runner;
        let (fg, bg) = if on {
            (p.accent, p.sel)
        } else {
            (p.dim, p.panel)
        };
        let n = c.text(
            at,
            b.y + 4,
            &format!(" {} ", h.info().name),
            fg,
            Some(bg),
            on,
        );
        c.reg(at, b.y + 4, n, 1, Click::Runner(i));
        at += n + 1;
    }
    label(c, 6, "What is sent");
    label(c, 10, "Estimated cost");
    if let Some((request, estimates)) = &asked.ready {
        let sent = [
            format!(
                "{} and short excerpts from {}",
                plural(request.findings, "finding"),
                plural(request.sessions, "session")
            ),
            match request.files.as_slice() {
                [] => "no agent file".to_owned(),
                files => files.join(", "),
            },
            "secrets already replaced".to_owned(),
        ];
        for (line, y) in sent.iter().zip(b.y + 6..) {
            c.text(value, y, &clip(line, room), p.fg, None, false);
        }
        let e = &estimates[asked.runner];
        let cost = format!(
            "about {} tokens in, {} out",
            tokens(e.input),
            tokens(e.output)
        );
        c.text(value, b.y + 10, &cost, p.fg, None, true);
        if let (Some(usd), true) = (e.usd, app.dollars) {
            let usd = format!("about {} at API prices", dollars(usd));
            c.text(value, b.y + 11, &usd, p.dim, None, false);
        }
    } else {
        c.text(value, b.y + 6, "collecting it…", p.dim, None, false);
    }
    label(c, 13, "What it adds");
    let adds = [
        "Lines that change nothing, and clearer rewrites",
        "A check of the findings marked possible",
        "Information the agent was missing",
    ];
    for (line, y) in adds.iter().zip(b.y + 13..) {
        c.text(value, y, line, p.fg, None, false);
    }
    let harness = asked.harness();
    let note = format!(
        "The excerpts go to {}'s provider. It cannot change your files. Rewrites come \
         back as diffs for you to confirm.",
        harness.info().name
    );
    let last = b.bottom() - 4;
    let y = paragraph(c, (x, b.y + 17, w), last, &note, p.dim);
    if let Some(limits) = runner::limits(harness) {
        paragraph(c, (x, y, w), last, limits, p.warn);
    }
    let buttons = b.bottom() - 2;
    if asked.running() {
        let text = format!("▸ running in {}…", harness.info().name);
        let n = c.text(x, buttons, &text, p.accent, None, true);
        button(c, x + n + 2, buttons, "esc stop", false, ESC);
        return;
    }
    let ready = asked.ready.is_some();
    let next = button(c, x, buttons, "enter run", ready, ENTER);
    button(c, next, buttons, "esc cancel", false, ESC);
}

fn report(c: &mut Canvas, app: &App, at: usize) {
    let b = open(c, 76, 20, "Export a report");
    let p = c.p;
    let x = b.x + 4;
    let global = app.is_global(app.project);
    let path = app.selected_project().map_or("", |p| p.path.as_str());
    let (about, args) = match global {
        true => ("your global setup".to_owned(), "--global".to_owned()),
        false => (app.name(path), app.env.tilde(path.as_ref())),
    };
    let w = b.w - 8;
    c.text(
        x,
        b.y + 2,
        &clip(&format!("For {about}"), w),
        p.dim,
        None,
        false,
    );
    for (i, format) in Format::ALL.into_iter().enumerate() {
        let (name, what) = match format {
            Format::Html => ("HTML", "one file, opens in any browser"),
            Format::Md => ("Markdown", "for a pull request or a wiki"),
            Format::Json => ("JSON", "every finding, for scripts"),
        };
        let (y, on) = (b.y + 4 + i as i32 * 2, i == at);
        if on {
            c.fill(Rect::new(b.x + 2, y, b.w - 4, 1), p.sel);
        }
        let (mark, fg) = if on {
            ("●", p.accent)
        } else {
            ("○", p.dim)
        };
        c.text(x, y, mark, fg, None, false);
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(x + 3, y, name, fg, None, on);
        c.text(x + 16, y, what, p.dim, None, false);
        c.reg(b.x + 2, y, b.w - 4, 1, Click::Format(i));
    }
    let note = "Session titles and excerpts are left out unless you add --evidence.";
    c.text(x, b.y + 11, note, p.dim, None, false);
    c.text(x, b.y + 13, "Same thing, headless", p.dim, None, false);
    let same = format!("aioptim report {args} --format {}", Format::ALL[at].name());
    c.text(x, b.y + 14, &clip(&same, w), p.accent, None, false);
    let next = button(c, x, b.y + 17, "enter write", true, ENTER);
    button(c, next, b.y + 17, "esc cancel", false, ESC);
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
