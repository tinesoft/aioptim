//! Findings and sources as plain text.

use std::io::{self, Write};
use std::path::Path;

use aioptim_core::{
    AppliedFix, DiffLine, Env, FileChange, FileDiff, Finding, FixKind, FixResult, HarnessId,
    Impact, LaterEdits, LineChange, Preview, ProjectReport, Report, Retro, RetroEstimate,
    RetroRequest, SourceReport, UndoPreview, Verdict, ENOUGH_SESSIONS,
};
use chrono::Local;

use crate::runner;
use crate::style::Style;

/// `950`, `12k`, `3.4M`.
pub(crate) fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_499 => format!("{:.0}k", n as f64 / 1e3),
        999_500..=9_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.0}M", n as f64 / 1e6),
    }
}

/// `40s`, `12m`, `3h 05m`.
pub(crate) fn time(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

pub(crate) fn dollars(usd: f64) -> String {
    if usd < 10.0 {
        format!("${usd:.2}")
    } else {
        format!("${usd:.0}")
    }
}

pub(crate) fn plural(n: u32, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// Session text can hold control characters, which could rewrite the terminal.
fn safe(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub(crate) fn report(
    out: &mut dyn Write,
    report: &Report,
    env: &Env,
    days: Option<i64>,
    s: Style,
) -> io::Result<()> {
    let window = match days {
        Some(n) => format!("the last {n} days"),
        None => "all time".to_owned(),
    };
    if report.projects.is_empty() {
        writeln!(out, "No sessions found in {window}.")?;
        writeln!(out, "See what aioptim can read with: aioptim sources")?;
        return Ok(());
    }
    let (with, without): (Vec<_>, Vec<_>) = report.projects.iter().partition(|p| open(p));
    for p in &with {
        let name = if p.path.is_empty() {
            "(no project)".to_owned()
        } else {
            env.tilde(Path::new(&p.path))
        };
        project(out, &name, p, s)?;
    }
    let global = report.global.iter().find(|g| open(g));
    if let Some(g) = global {
        project(out, "Your global setup (every project)", g, s)?;
    }
    if !without.is_empty() {
        writeln!(
            out,
            "{}",
            s.dim(&format!(
                "Nothing to fix in {} in {window}.",
                plural(without.len() as u32, "other project")
            ))
        )?;
    }
    let applied = report.findings();
    let applied = applied.filter(|f| f.is_applied()).count();
    if applied > 0 {
        let (s_, have) = if applied == 1 {
            ("", "has")
        } else {
            ("s", "have")
        };
        writeln!(
            out,
            "{}",
            s.dim(&format!(
                "{applied} finding{s_} {have} a fix applied. See if it works with: aioptim undo"
            ))
        )?;
    }
    let dismissed = report.findings().filter(|f| f.is_dismissed()).count();
    if dismissed > 0 {
        writeln!(
            out,
            "{}",
            s.dim(&format!(
                "{} dismissed by a retro. They come back when the next one doesn't.",
                plural(dismissed as u32, "possible finding")
            ))
        )?;
    }
    if !with.is_empty() || global.is_some() {
        writeln!(
            out,
            "{}",
            s.dim(&format!(
                "Sessions from {window}. Savings are estimates; tokens are weighted by price."
            ))
        )?;
    }
    Ok(())
}

/// Whether there is something left to do.
fn open(p: &ProjectReport) -> bool {
    p.findings.iter().any(Finding::is_open)
}

fn project(out: &mut dyn Write, name: &str, p: &ProjectReport, s: Style) -> io::Result<()> {
    let mut facts = vec![plural(p.sessions, "session")];
    facts.extend(p.tokens.map(|t| format!("{} tokens", tokens(t))));
    facts.extend(p.usd.map(|d| format!("{} at API prices", dollars(d))));
    facts.push(format!("{} active", time(p.active_ms)));
    writeln!(out, "{}", s.bold(&safe(name)))?;
    writeln!(out, "{}\n", s.dim(&facts.join(" · ")))?;
    for f in p.findings.iter().filter(|f| f.is_open()) {
        finding(out, f, s)?;
    }
    Ok(())
}

fn finding(out: &mut dyn Write, f: &Finding, s: Style) -> io::Result<()> {
    let (mark, name) = impact(f.impact);
    let label = match f.impact {
        Impact::Unknown => format!("{mark} {:<6}", "-"),
        _ => format!("{mark} {name:<6}"),
    };
    let impact = match f.impact {
        Impact::High => s.bad(&label),
        Impact::Medium => s.accent(&label),
        Impact::Low | Impact::Unknown => s.dim(&label),
    };
    writeln!(out, "  {impact}  {}", s.bold(&safe(&f.title)))?;
    const PAD: &str = "            ";
    let mut facts = vec![f.rule.name().to_owned(), plural(f.sessions, "session")];
    match f.saving.tokens {
        // A retro estimates nothing, whatever the harness records.
        None if matches!(f.retro, Some(Verdict::Found)) => {}
        None => facts.push("saves — tokens".to_owned()),
        Some(0) => {}
        Some(t) => {
            let share = f.saving.token_share.unwrap_or(0.0) * 100.0;
            facts.push(format!("saves up to {} tokens ({share:.1}%)", tokens(t)));
        }
    }
    if f.saving.ms > 0 {
        facts.push(format!("saves up to {}", time(f.saving.ms)));
    }
    if f.possible.is_some() {
        facts.push("possible".to_owned());
    }
    match f.retro {
        Some(Verdict::Found) => facts.push("from the retro".to_owned()),
        Some(Verdict::Confirmed { .. }) => facts.push("confirmed by the retro".to_owned()),
        Some(Verdict::Dismissed { .. }) | None => {}
    }
    writeln!(out, "{PAD}{}", s.dim(&facts.join(" · ")))?;
    writeln!(out, "{PAD}{}", safe(&f.why))?;
    if let Some(why) = f.possible {
        writeln!(out, "{PAD}{why}")?;
    }
    if let Some(Verdict::Confirmed { why }) = &f.retro {
        writeln!(out, "{PAD}Retro: {}", safe(why))?;
    }
    if let Some(a) = &f.applied {
        let when = a.applied.with_timezone(&Local).format("%Y-%m-%d");
        writeln!(out, "{PAD}The fix of {when} didn't help: {}.", outcome(a))?;
    }
    let kind = f.fix.kind.name();
    let target = match &f.fix.target {
        Some(t) => format!("{kind} in {t}"),
        None => kind.to_owned(),
    };
    writeln!(
        out,
        "{PAD}{} {}",
        s.accent(&format!("Fix ({target}):")),
        safe(&f.fix.text)
    )?;
    for change in &f.fix.diff {
        let line = match change {
            LineChange::Add(l) => s.good(&format!("+ {}", safe(l))),
            LineChange::Remove(l) => s.bad(&format!("- {}", safe(l))),
        };
        writeln!(out, "{PAD}{line}")?;
    }
    for e in &f.evidence {
        writeln!(
            out,
            "{PAD}{}",
            s.dim(&format!(
                "{}  {}  {}  {}",
                e.date.with_timezone(&Local).format("%Y-%m-%d"),
                e.harness.code(),
                safe(&e.label),
                safe(e.title.as_deref().unwrap_or(&e.session)),
            ))
        )?;
    }
    let show = match f.fix.kind {
        FixKind::Habit => "Mark it as done",
        _ if f.fix.edits.is_empty() => "Copy the task for your harness",
        _ => "Show the change, then apply it",
    };
    writeln!(
        out,
        "{PAD}{}",
        s.dim(&format!("{show}: aioptim fix {}", f.id))
    )?;
    writeln!(out)
}

/// The mark and the name of an impact.
pub(crate) fn impact(impact: Impact) -> (&'static str, &'static str) {
    let mark = match impact {
        Impact::High => "▲",
        Impact::Medium => "■",
        Impact::Low => "▪",
        Impact::Unknown => "·",
    };
    (mark, impact.name())
}

/// `4.0 re-reads a session before, 1.2 after (70% lower)`.
pub(crate) fn outcome(a: &AppliedFix) -> String {
    if a.result == FixResult::NotMeasured {
        return if a.rule.is_retro() {
            "not measured: only a retro can see this problem".to_owned()
        } else {
            "not measured: no session from the 30 days before the fix shows the problem".to_owned()
        };
    }
    let before = format!("{:.1} {} a session before", a.before, a.unit);
    let Some(after) = a.after else {
        return format!(
            "{before}; too early to say ({} of {ENOUGH_SESSIONS} sessions)",
            a.sessions.min(ENOUGH_SESSIONS)
        );
    };
    let moved = || ((after / a.before - 1.0).abs() * 100.0).round();
    let result = match a.result {
        FixResult::TooEarly | FixResult::NotMeasured => "too early to say".to_owned(),
        FixResult::NoChange => "no change".to_owned(),
        FixResult::Lower => format!("{}% lower", moved()),
        FixResult::Higher if a.before > 0.0 => format!("{}% higher", moved()),
        FixResult::Higher => "higher".to_owned(),
    };
    format!("{before}, {after:.1} after ({result})")
}

/// What a fix is about, before its diff.
pub(crate) fn fix(out: &mut dyn Write, f: &Finding, s: Style) -> io::Result<()> {
    writeln!(out, "{}", s.bold(&safe(&f.title)))?;
    writeln!(out, "{}", safe(&f.why))?;
    if let Some(why) = f.possible {
        writeln!(out, "{why}")?;
    }
    let kind = f.fix.kind.name();
    writeln!(
        out,
        "\n{} {}\n",
        s.accent(&format!("Fix ({kind}):")),
        safe(&f.fix.text)
    )
}

pub(crate) fn brief(out: &mut dyn Write, brief: &str, s: Style) -> io::Result<()> {
    writeln!(
        out,
        "{}\n",
        s.dim("aioptim can't write this one. Copy this to your harness:")
    )?;
    for line in brief.lines() {
        writeln!(out, "{}", safe(line))?;
    }
    Ok(())
}

pub(crate) fn files(out: &mut dyn Write, files: &[FileDiff], s: Style) -> io::Result<()> {
    for f in files {
        let change = match f.change {
            FileChange::Create => " (new file)",
            FileChange::Edit => "",
            FileChange::Delete => " (deleted)",
        };
        writeln!(out, "{}{change}", s.bold(&safe(&f.name)))?;
        writeln!(out, "{}", s.dim(&safe(&f.path.display().to_string())))?;
        match f.later_edits {
            LaterEdits::None => {}
            LaterEdits::Kept => writeln!(out, "Edited since the fix. Those edits stay.")?,
            LaterEdits::Lost => writeln!(
                out,
                "{}",
                s.bad("The same lines were edited since the fix. This drops those edits.")
            )?,
        }
        for line in &f.lines {
            let line = match line {
                DiffLine::Same(l) => format!("  {}", safe(l)),
                DiffLine::Add(l) => s.good(&format!("+ {}", safe(l))),
                DiffLine::Remove(l) => s.bad(&format!("- {}", safe(l))),
                DiffLine::Skip => s.dim("  ⋯"),
            };
            writeln!(out, "  {line}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

pub(crate) fn cost(out: &mut dyn Write, p: &Preview, s: Style) -> io::Result<()> {
    let cost = match p.always_loaded {
        0 => "none".to_owned(),
        n => format!("{n:+} tokens a session"),
    };
    writeln!(out, "Always loaded: {cost}")?;
    if p.global {
        writeln!(
            out,
            "{}",
            s.accent("This changes your setup for every project.")
        )?;
    }
    writeln!(
        out,
        "{}",
        s.dim("A backup is kept. Nothing is committed to Git.")
    )
}

pub(crate) fn undo(out: &mut dyn Write, p: &UndoPreview, s: Style) -> io::Result<()> {
    writeln!(out, "Undo “{}”\n", s.bold(&safe(&p.title)))?;
    files(out, &p.files, s)?;
    if p.files.is_empty() {
        writeln!(out, "No file changes. aioptim forgets that you did this.")?;
    }
    if p.global {
        writeln!(
            out,
            "{}",
            s.accent("This changes your setup for every project.")
        )?;
    }
    Ok(())
}

pub(crate) fn applied(
    out: &mut dyn Write,
    fixes: &[AppliedFix],
    env: &Env,
    s: Style,
) -> io::Result<()> {
    if fixes.is_empty() {
        return writeln!(out, "No fix is applied. Find some with: aioptim findings");
    }
    for a in fixes {
        let place = match a.project.as_str() {
            "" => "global setup".to_owned(),
            path => env.tilde(Path::new(path)),
        };
        writeln!(out, "{}  {}", s.accent(&a.id), s.bold(&safe(&a.title)))?;
        let what = match a.files.is_empty() {
            true => "habit".to_owned(),
            false => format!("{} in {}", a.kind.name(), a.files.join(", ")),
        };
        writeln!(
            out,
            "  {}",
            s.dim(&safe(&format!(
                "{place} · {what} · {}",
                a.applied.with_timezone(&Local).format("%Y-%m-%d")
            )))
        )?;
        let result = outcome(a);
        let result = match a.result {
            FixResult::Lower => s.good(&result),
            FixResult::Higher => s.bad(&result),
            FixResult::NoChange => s.accent(&result),
            FixResult::TooEarly | FixResult::NotMeasured => s.dim(&result),
        };
        writeln!(out, "  {result}\n")?;
    }
    writeln!(
        out,
        "{}",
        s.dim(
            "Before is the 30 days before the fix. This is a trend: something else may have \
             changed too.\nTake one back with: aioptim undo <id>"
        )
    )
}

/// What a retro sends, where, and what it costs. The question comes after it.
pub(crate) fn retro(
    out: &mut dyn Write,
    r: &RetroRequest,
    e: &RetroEstimate,
    harness: HarnessId,
    env: &Env,
    s: Style,
) -> io::Result<()> {
    let name = harness.info().name;
    let mut row = |label: &str, text: &str| {
        writeln!(out, "{} {}", s.dim(&format!("{label:<16}")), safe(text))
    };
    row("Project", &env.tilde(Path::new(&r.project)))?;
    row("Run with", name)?;
    row(
        "What is sent",
        &format!(
            "{} and short excerpts from {}",
            plural(r.findings, "finding"),
            plural(r.sessions, "session")
        ),
    )?;
    if !r.files.is_empty() {
        row("", &r.files.join(", "))?;
    }
    row("", "secrets already replaced")?;
    row(
        "Estimated cost",
        &format!(
            "about {} tokens in, {} out",
            tokens(e.input),
            tokens(e.output)
        ),
    )?;
    if let Some(usd) = e.usd {
        let model = e.model.as_deref().unwrap_or_default();
        let usd = dollars(usd);
        row("", &format!("about {usd} at API prices, with {model}"))?;
    }
    writeln!(
        out,
        "\nThe excerpts go to {name}'s provider. It cannot change your files. Rewrites come back as \
         diffs for you to confirm."
    )?;
    if let Some(limits) = runner::limits(harness) {
        writeln!(out, "{limits}")?;
    }
    writeln!(out)
}

pub(crate) fn retro_done(out: &mut dyn Write, r: &Retro, env: &Env, s: Style) -> io::Result<()> {
    writeln!(
        out,
        "{}",
        s.good(&format!(
            "Retro done: {}, {} confirmed, {} dismissed.",
            plural(r.added, "new finding"),
            r.confirmed,
            r.dismissed
        ))
    )?;
    if r.dropped > 0 {
        let (s_, they) = if r.dropped == 1 {
            ("", "it")
        } else {
            ("s", "they")
        };
        writeln!(
            out,
            "Left out {} answer{s_}: {they} cited no evidence that was sent, or didn't keep to the \
             format.",
            r.dropped
        )?;
    }
    let project = env.tilde(Path::new(&r.project));
    writeln!(out, "See them with: aioptim findings --project {project}")
}

pub(crate) fn sources(
    out: &mut dyn Write,
    sources: &[SourceReport],
    env: &Env,
    s: Style,
) -> io::Result<()> {
    writeln!(
        out,
        "{}",
        s.dim(&format!(
            "{:<4} {:<16} {:<10} {:>8}  store",
            "", "harness", "finds", "sessions"
        ))
    )?;
    for h in sources {
        let (sessions, store) = if !h.supported {
            ("-".to_owned(), "not read yet".to_owned())
        } else if h.stores.is_empty() && h.sessions == 0 {
            ("-".to_owned(), "not found".to_owned())
        } else {
            let stores: Vec<_> = h.stores.iter().map(|p| env.tilde(p)).collect();
            (h.sessions.to_string(), stores.join(", "))
        };
        let line = format!(
            "{:<4} {:<16} {:<10} {sessions:>8}  {store}",
            h.harness.code(),
            h.name,
            h.tier.name(),
        );
        let line = line.trim_end();
        writeln!(
            out,
            "{}",
            if h.supported {
                line.to_owned()
            } else {
                s.dim(line)
            }
        )?;
        if let Some(first) = h.problems.first() {
            writeln!(
                out,
                "     {}",
                s.accent(&format!(
                    "{} with a problem, such as: {}",
                    plural(h.problems.len() as u32, "file"),
                    safe(first)
                ))
            )?;
        }
    }
    Ok(())
}
