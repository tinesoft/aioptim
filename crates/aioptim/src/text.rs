//! Findings and sources as plain text.

use std::io::{self, Write};
use std::path::Path;

use aioptim_core::{
    Env, Finding, FixKind, Impact, LineChange, ProjectReport, Report, SourceReport,
};
use chrono::Local;

use crate::style::Style;

/// `950`, `12k`, `3.4M`.
fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_499 => format!("{:.0}k", n as f64 / 1e3),
        999_500..=9_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.0}M", n as f64 / 1e6),
    }
}

/// `40s`, `12m`, `3h 05m`.
fn time(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

fn dollars(usd: f64) -> String {
    if usd < 10.0 {
        format!("${usd:.2}")
    } else {
        format!("${usd:.0}")
    }
}

fn plural(n: u32, word: &str) -> String {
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
    let (with, without): (Vec<_>, Vec<_>) =
        report.projects.iter().partition(|p| !p.findings.is_empty());
    for p in &with {
        let name = if p.path.is_empty() {
            "(no project)".to_owned()
        } else {
            env.tilde(Path::new(&p.path))
        };
        project(out, &name, p, s)?;
    }
    let global = report.global.iter().find(|g| !g.findings.is_empty());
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

fn project(out: &mut dyn Write, name: &str, p: &ProjectReport, s: Style) -> io::Result<()> {
    let mut facts = vec![plural(p.sessions, "session")];
    facts.extend(p.tokens.map(|t| format!("{} tokens", tokens(t))));
    facts.extend(p.usd.map(|d| format!("{} at API prices", dollars(d))));
    facts.push(format!("{} active", time(p.active_ms)));
    writeln!(out, "{}", s.bold(&safe(name)))?;
    writeln!(out, "{}\n", s.dim(&facts.join(" · ")))?;
    for f in &p.findings {
        finding(out, f, s)?;
    }
    Ok(())
}

fn finding(out: &mut dyn Write, f: &Finding, s: Style) -> io::Result<()> {
    let impact = match f.impact {
        Impact::High => s.bad("▲ high  "),
        Impact::Medium => s.accent("■ medium"),
        Impact::Low => s.dim("▪ low   "),
        Impact::Unknown => s.dim("· -     "),
    };
    writeln!(out, "  {impact}  {}", s.bold(&safe(&f.title)))?;
    let mut facts = vec![f.rule.name().to_owned(), plural(f.sessions, "session")];
    match f.saving.tokens {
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
    const PAD: &str = "            ";
    writeln!(out, "{PAD}{}", s.dim(&facts.join(" · ")))?;
    writeln!(out, "{PAD}{}", safe(&f.why))?;
    if let Some(why) = f.possible {
        writeln!(out, "{PAD}{why}")?;
    }
    let kind = match f.fix.kind {
        FixKind::Check => "check",
        FixKind::Config => "config",
        FixKind::Skill => "skill",
        FixKind::Pointer => "pointer",
        FixKind::Rule => "rule",
        FixKind::Habit => "habit",
    };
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
    writeln!(out)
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
