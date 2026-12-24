//! Reports on one project, as one HTML file, Markdown or JSON. They are made to be shared, so they
//! hold no session title and no excerpt unless asked, and show the home folder as `~`.
//!
//! Findings quote sessions and files, which can hold anything: all of it is redacted, and escaped
//! for the format.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use aioptim_core::redact::redact;
use aioptim_core::{AppliedFix, Env, Finding, Impact, LineChange, ProjectReport, Verdict};
use chrono::{DateTime, Local, Utc};
use serde_json::{json, Value};

use crate::text::{dollars, kind, outcome, plural, time, tokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// One file that opens in any browser
    Html,
    /// For a pull request or a wiki
    #[value(alias = "markdown")]
    Md,
    /// Every finding, for scripts
    Json,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Html, Format::Md, Format::Json];

    /// Also the ending of the file.
    pub fn name(self) -> &'static str {
        match self {
            Format::Html => "html",
            Format::Md => "md",
            Format::Json => "json",
        }
    }
}

/// What a report is about.
pub struct Contents<'a> {
    pub project: &'a ProjectReport,
    /// It is about the user's own setup.
    pub global: bool,
    /// Every applied fix; those of other projects are left out.
    pub applied: &'a [AppliedFix],
    pub since_days: Option<u32>,
    pub now: DateTime<Utc>,
    /// Whether to show session titles, and the findings' quotes from sessions.
    pub evidence: bool,
}

/// Writes `aioptim-<project>.<format>` in the current folder, and returns its path. It never
/// replaces a file: the next one is called `aioptim-<project>-2`.
pub fn write(env: &Env, format: Format, contents: &Contents) -> io::Result<PathBuf> {
    let text = render(env, format, contents)?;
    let name: String = contents
        .name()
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') => c,
            _ => '-',
        })
        .collect();
    let ending = format.name();
    let mut n = 1;
    loop {
        let file = match n {
            1 => format!("aioptim-{name}.{ending}"),
            n => format!("aioptim-{name}-{n}.{ending}"),
        };
        let path = env.cwd().join(file);
        match File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

fn render(env: &Env, format: Format, contents: &Contents) -> io::Result<String> {
    let report = Report::new(env, contents);
    match format {
        Format::Html => Ok(html(&report)),
        Format::Md => Ok(markdown(&report)),
        Format::Json => json(&report, contents),
    }
}

impl Contents<'_> {
    fn name(&self) -> String {
        let folder = Path::new(&self.project.path).file_name();
        match folder.map(|n| n.to_string_lossy().into_owned()) {
            _ if self.global => "global-setup".to_owned(),
            Some(name) => name,
            None => "no-project".to_owned(),
        }
    }
}

/// What the formats share.
struct Report {
    safe: Safe,
    title: String,
    facts: String,
    findings: Vec<Finding>,
    dismissed: u32,
    applied: Vec<AppliedFix>,
    note: String,
}

impl Report {
    fn new(env: &Env, c: &Contents) -> Report {
        let p = c.project;
        let mut facts = vec![plural(p.sessions, "session")];
        facts.extend(p.tokens.map(|t| format!("{} tokens", tokens(t))));
        facts.extend(p.usd.map(|d| format!("{} at API prices", dollars(d))));
        facts.push(format!("{} active", time(p.active_ms)));
        facts.push(match c.since_days {
            Some(n) => format!("last {}", plural(n, "day")),
            None => "all time".to_owned(),
        });
        let findings = p.findings.iter().filter(|f| f.is_open()).cloned();
        let applied = c.applied.iter().filter(|a| match c.global {
            true => a.global,
            false => !a.global && a.project == p.path,
        });
        let (findings, applied) = match c.evidence {
            true => (findings.collect(), applied.cloned().collect()),
            false => (
                findings.map(Finding::without_excerpts).collect(),
                applied.cloned().map(AppliedFix::without_excerpts).collect(),
            ),
        };
        Report {
            safe: Safe {
                home: env.home().display().to_string(),
            },
            title: match c.global {
                true => "What to change in the global setup".to_owned(),
                false => format!("What to change in {}", c.name()),
            },
            facts: facts.join(" · "),
            findings,
            dismissed: p.findings.iter().filter(|f| f.is_dismissed()).count() as u32,
            applied,
            note: format!(
                "Made by aioptim on {}. Savings are estimates, and tokens are weighted by price.",
                day(c.now)
            ),
        }
    }

    /// What is said below a finding's title.
    fn about(&self, f: &Finding) -> String {
        let impact = match f.impact {
            Impact::High => "high impact",
            Impact::Medium => "medium impact",
            Impact::Low => "low impact",
            Impact::Unknown => "impact unknown",
        };
        let mut facts = vec![
            impact.to_owned(),
            f.rule.name().to_owned(),
            plural(f.sessions, "session"),
        ];
        match f.saving.tokens {
            None => facts.push("saves — tokens".to_owned()),
            Some(0) => {}
            Some(t) => facts.push(format!("saves up to {} tokens", tokens(t))),
        }
        facts.extend(f.saving.usd.filter(|usd| *usd > 0.0).map(dollars));
        if f.saving.ms > 0 {
            facts.push(format!("saves up to {}", time(f.saving.ms)));
        }
        match &f.retro {
            _ if f.possible.is_some() => facts.push("possible".to_owned()),
            Some(Verdict::Found) => facts.push("from the retro".to_owned()),
            Some(Verdict::Confirmed { .. }) => facts.push("confirmed by the retro".to_owned()),
            _ => {}
        }
        facts.join(" · ")
    }

    /// The sentences of a finding: why, what is unsure, and what to do.
    fn sentences(&self, f: &Finding) -> Vec<String> {
        let mut out = vec![f.why.clone()];
        out.extend(f.possible.map(|why| format!("Possible: {why}")));
        let target = f.fix.target.as_ref();
        let target = target.map_or(String::new(), |t| format!(" in {t}"));
        out.push(format!(
            "Fix ({}{target}): {}",
            kind(f.fix.kind),
            f.fix.text
        ));
        out
    }

    fn sessions(&self, f: &Finding) -> Vec<String> {
        let line = |e: &aioptim_core::Evidence| {
            let title = e.title.as_deref();
            let title = title.map_or(String::new(), |t| format!(" · {t}"));
            let name = e.harness.info().name;
            format!("{} · {name} · {}{title}", day(e.date), e.label)
        };
        f.evidence.iter().map(line).collect()
    }

    fn dismissed(&self) -> Option<String> {
        let what = plural(self.dismissed, "possible finding");
        (self.dismissed > 0).then(|| format!("The retro dismissed {what}."))
    }
}

fn day(date: DateTime<Utc>) -> String {
    date.with_timezone(&Local).format("%Y-%m-%d").to_string()
}

fn diff(f: &Finding) -> impl Iterator<Item = (char, &str)> {
    f.fix.diff.iter().map(|change| match change {
        LineChange::Add(line) => ('+', line.as_str()),
        LineChange::Remove(line) => ('-', line.as_str()),
    })
}

struct Safe {
    home: String,
}

impl Safe {
    /// Without secrets, control characters and the user's home folder. Lines stay.
    fn text(&self, text: &str) -> String {
        let text = redact(text);
        let text = match self.home.len() {
            0 | 1 => text.into_owned(),
            _ => text.replace(&self.home, "~"),
        };
        text.chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect()
    }

    fn line(&self, text: &str) -> String {
        let text = self.text(text);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// The pieces of a line, and whether each stands between backquotes. A backquote without another
/// one is only a character.
fn pieces(line: &str) -> Vec<(bool, &str)> {
    let parts: Vec<&str> = line.split('`').collect();
    if parts.len().is_multiple_of(2) {
        return vec![(false, line)];
    }
    let pieces = parts.into_iter().enumerate();
    pieces
        .map(|(i, part)| (!i.is_multiple_of(2), part))
        .collect()
}

// ---- HTML

/// Nothing in the page runs or loads anything, even if text got through unescaped.
const HEAD: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
:root { color-scheme: light dark; --dim: #6b6b6b; --line: #ddd; --add: #1a7f37; --del: #b42318; --accent: #a85b00; }
@media (prefers-color-scheme: dark) { :root { --dim: #a0a0a0; --line: #3a3a3a; --add: #5fc27e; --del: #f08a80; --accent: #f0a94a; } }
body { font: 16px/1.55 system-ui, sans-serif; max-width: 52rem; margin: 2.5rem auto; padding: 0 1rem; overflow-wrap: anywhere; }
h1 { font-size: 1.6rem; margin-bottom: .25rem; }
h2 { font-size: 1.25rem; margin-top: 2.5rem; }
h3 { font-size: 1.05rem; margin-bottom: .1rem; }
article { border-top: 1px solid var(--line); padding: .25rem 0 1rem; }
p { margin: .4rem 0; }
.about, li, footer { color: var(--dim); font-size: .9rem; }
.high { color: var(--accent); font-weight: 600; }
code, pre { font: .9em/1.5 ui-monospace, monospace; }
pre { border: 1px solid var(--line); border-radius: 6px; padding: .6rem .8rem; white-space: pre-wrap; }
ins { color: var(--add); text-decoration: none; } del { color: var(--del); text-decoration: none; }
footer { border-top: 1px solid var(--line); margin-top: 2rem; padding-top: 1rem; }
</style>
"#;

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn html(r: &Report) -> String {
    let line = |text: &str| -> String {
        let text = r.safe.line(text);
        let pieces = pieces(&text).into_iter();
        pieces
            .map(|(code, text)| match code {
                true => format!("<code>{}</code>", escaped(text)),
                false => escaped(text),
            })
            .collect()
    };
    let title = escaped(&r.safe.line(&r.title));
    let mut out = format!("{HEAD}<title>{title}</title>\n</head>\n<body>\n<h1>{title}</h1>\n");
    out += &format!("<p class=\"about\">{}</p>\n", line(&r.facts));
    if r.findings.is_empty() {
        out += "<p>Nothing to fix.</p>\n";
    }
    for f in &r.findings {
        let class = match f.impact {
            Impact::High => "about high",
            _ => "about",
        };
        out += &format!(
            "<article>\n<h3>{}</h3>\n<p class=\"{class}\">{}</p>\n",
            line(&f.title),
            line(&r.about(f))
        );
        for text in r.sentences(f) {
            out += &format!("<p>{}</p>\n", line(&text));
        }
        if !f.fix.diff.is_empty() {
            let lines = diff(f).map(|(sign, text)| {
                let tag = if sign == '+' { "ins" } else { "del" };
                let text = escaped(&r.safe.text(text));
                format!("<{tag}>{sign} {text}</{tag}>")
            });
            let lines: Vec<_> = lines.collect();
            out += &format!("<pre>{}</pre>\n", lines.join("\n"));
        } else if let Some(brief) = &f.fix.brief {
            out += &format!("<pre>{}</pre>\n", escaped(&r.safe.text(brief)));
        }
        let sessions = r.sessions(f);
        if !sessions.is_empty() {
            let items = sessions.iter().map(|s| format!("<li>{}</li>\n", line(s)));
            out += &format!("<ul>\n{}</ul>\n", items.collect::<String>());
        }
        out += "</article>\n";
    }
    if let Some(text) = r.dismissed() {
        out += &format!("<p class=\"about\">{text}</p>\n");
    }
    if !r.applied.is_empty() {
        out += "<h2>Before and after</h2>\n";
        for a in &r.applied {
            out += &format!(
                "<article>\n<h3>{}</h3>\n<p class=\"about\">applied {} · {}</p>\n</article>\n",
                line(&a.title),
                day(a.applied),
                line(&outcome(a))
            );
        }
    }
    out + &format!("<footer>{}</footer>\n</body>\n</html>\n", line(&r.note))
}

// ---- Markdown

fn markdown(r: &Report) -> String {
    let line = |text: &str| -> String {
        let text = r.safe.line(text);
        let mut out = String::new();
        for (code, piece) in pieces(&text) {
            if code {
                out += &format!("`{piece}`");
                continue;
            }
            for c in piece.chars() {
                match c {
                    // GitHub would tell the person with that name.
                    '@' => out.push_str("@<!-- -->"),
                    '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&' | '#' | '|' | '!'
                    | '~' => out.extend(['\\', c]),
                    c => out.push(c),
                }
            }
        }
        out
    };
    let mut out = format!("# {}\n\n{}\n", line(&r.title), line(&r.facts));
    if r.findings.is_empty() {
        out += "\nNothing to fix.\n";
    }
    for f in &r.findings {
        out += &format!("\n## {}\n\n_{}_\n", line(&f.title), line(&r.about(f)));
        for text in r.sentences(f) {
            out += &format!("\n{}\n", line(&text));
        }
        if !f.fix.diff.is_empty() {
            let lines: Vec<_> = diff(f)
                .map(|(sign, text)| format!("{sign} {}", r.safe.text(text)))
                .collect();
            out += &fenced("diff", &lines.join("\n"));
        } else if let Some(brief) = &f.fix.brief {
            out += &fenced("text", &r.safe.text(brief));
        }
        let sessions = r.sessions(f);
        if !sessions.is_empty() {
            out.push('\n');
        }
        for s in sessions {
            out += &format!("- {}\n", line(&s));
        }
    }
    if let Some(text) = r.dismissed() {
        out += &format!("\n{text}\n");
    }
    if !r.applied.is_empty() {
        out += "\n## Before and after\n\n";
        for a in &r.applied {
            let (title, result) = (line(&a.title), line(&outcome(a)));
            out += &format!("- {title}: applied {}, {result}\n", day(a.applied));
        }
    }
    out + &format!("\n---\n\n{}\n", line(&r.note))
}

/// A code block that no backquotes in the text can end.
fn fenced(language: &str, text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("\n{fence}{language}\n{}\n{fence}\n", text.trim_end())
}

// ---- JSON

fn json(r: &Report, c: &Contents) -> io::Result<String> {
    let p = c.project;
    let mut value = json!({
        "project": p.path,
        "global": c.global,
        "date": c.now,
        "since_days": c.since_days,
        "harnesses": p.harnesses,
        "sessions": p.sessions,
        "tokens": p.tokens,
        "usd": p.usd,
        "active_ms": p.active_ms,
        "findings": r.findings,
        "dismissed": r.dismissed,
        "applied": r.applied,
    });
    clean(&mut value, &r.safe);
    let mut text = serde_json::to_string_pretty(&value).map_err(io::Error::from)?;
    text.push('\n');
    Ok(text)
}

fn clean(value: &mut Value, safe: &Safe) {
    match value {
        Value::String(text) => *text = safe.text(text),
        Value::Array(all) => all.iter_mut().for_each(|v| clean(v, safe)),
        Value::Object(all) => all.values_mut().for_each(|v| clean(v, safe)),
        _ => {}
    }
}
