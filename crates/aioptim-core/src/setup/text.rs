//! Agent files as sections and instructions.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::guardrails::Guardrails;
use crate::command::Line;
use crate::model::estimate_tokens;

/// A `##` heading and what is under it.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    pub heading: String,
    /// The number of the heading's line, from 1.
    pub first: usize,
    /// With the heading, without the empty lines at the end.
    pub lines: Vec<String>,
    /// The files and folders it names.
    pub paths: Vec<String>,
    /// The commands it names, as a session records them.
    pub commands: Vec<String>,
}

impl Section {
    pub fn tokens(&self) -> u64 {
        self.lines.iter().map(|l| estimate_tokens(l) + 1).sum()
    }

    pub fn slug(&self) -> String {
        let words: Vec<String> = self
            .heading
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .take(5)
            .map(str::to_lowercase)
            .collect();
        words.join("-")
    }
}

/// Whether each line is inside a fenced block, its fences included.
pub(crate) fn fences(text: &str) -> Vec<bool> {
    let mut fenced = false;
    text.lines()
        .map(|l| {
            let fence = l.trim_start().starts_with("```");
            let inside = fenced || fence;
            fenced ^= fence;
            inside
        })
        .collect()
}

pub(crate) fn sections(text: &str) -> Vec<Section> {
    let fenced = fences(text);
    let mut out: Vec<Section> = vec![];
    let mut open = false;
    for (n, line) in text.lines().enumerate() {
        if !fenced[n] && line.starts_with("# ") {
            open = false;
        } else if !fenced[n] && line.starts_with("## ") {
            open = true;
            out.push(Section {
                heading: line[3..].trim().to_owned(),
                first: n + 1,
                lines: vec![],
                paths: vec![],
                commands: vec![],
            });
        }
        if let (true, Some(section)) = (open, out.last_mut()) {
            section.lines.push(line.to_owned());
            let code: Vec<&str> = if fenced[n] {
                vec![line]
            } else {
                line.split('`').skip(1).step_by(2).collect()
            };
            for code in code {
                let read = Line::read(code);
                // `src/api/` alone names a folder; `cargo test src/api` names a command too.
                if code.trim().contains(' ') {
                    section.commands.extend(read.names);
                } else if code.contains('/') || code.contains('.') {
                    section.paths.push(code.trim_matches('/').to_owned());
                }
                section.paths.extend(read.paths);
            }
        }
    }
    for s in &mut out {
        while s.lines.last().is_some_and(|l| l.trim().is_empty()) {
            s.lines.pop();
        }
    }
    out
}

/// A line that only repeats another file, with its number.
type Numbered = (usize, String);

/// The lines that say which scripts there are, or draw the folder tree.
pub(crate) fn lookups(root: &Path, text: &str, rails: &Guardrails) -> Vec<Numbered> {
    let fenced = fences(text);
    let mut scripts = vec![];
    let mut tree = vec![];
    for (n, line) in text.lines().enumerate() {
        if fenced[n] && line.contains(['├', '└']) {
            tree.push((n + 1, line.to_owned()));
        } else if says_a_script(line, fenced[n], rails) {
            scripts.push((n + 1, line.to_owned()));
        }
    }
    let exist = tree
        .iter()
        .filter(|(_, l)| {
            let name = l.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '.');
            let name = name.split_whitespace().next().unwrap_or("");
            !name.is_empty() && root.join(name.trim_end_matches('/')).exists()
        })
        .count();
    let mut out = vec![];
    if scripts.len() >= 3 {
        out.append(&mut scripts);
    }
    if exist >= 3 {
        out.append(&mut tree);
    }
    out.sort();
    out
}

/// `- pnpm test: run the tests`, when `test` is a script. More words may say something new.
fn says_a_script(line: &str, fenced: bool, rails: &Guardrails) -> bool {
    let (code, rest) = if fenced {
        line.split_once('#').unwrap_or((line, ""))
    } else {
        let mut parts = line.splitn(3, '`');
        let (Some(before), Some(code), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        if before.contains(char::is_alphabetic) || rest.contains('`') {
            return false;
        }
        (code, rest)
    };
    let words: Vec<&str> = code.split_whitespace().collect();
    let name = match words.as_slice() {
        ["npm" | "pnpm" | "yarn" | "bun", "run", name]
        | ["npm" | "pnpm" | "yarn" | "make" | "just", name] => *name,
        _ => return false,
    };
    let explained = rest
        .split_whitespace()
        .filter(|w| w.contains(char::is_alphabetic));
    rails.scripts.contains_key(name) && explained.count() <= 4
}

/// The instructions that only say what not to do, with the number of their first line.
pub(crate) fn bare_prohibitions(text: &str) -> Vec<Numbered> {
    static RES: OnceLock<[Regex; 2]> = OnceLock::new();
    let [forbids, guides] = RES.get_or_init(|| {
        [
            r"(?i)\b(never|do not|don['’]t|must not|avoid)\b",
            r"(?i)\b(instead|use|prefer|run|keep|write|put|leave|only|ask|read|always|add|call|rather|first|should|unless|without|except|until|before|but|see|follow|make sure|then|create|rebase|start|move|check)\b",
        ]
        .map(|re| Regex::new(re).expect("a valid pattern"))
    });
    let fenced = fences(text);
    // An instruction goes on over the lines that follow it.
    let mut units: Vec<Numbered> = vec![];
    let mut open = false;
    for (n, line) in text.lines().enumerate() {
        let l = line.trim();
        if fenced[n] || l.is_empty() || l.starts_with(['#', '|', '>', '<']) {
            open = false;
            continue;
        }
        let bullet = l
            .strip_prefix(['-', '*', '+'])
            .filter(|r| r.starts_with(' '))
            .or_else(|| {
                l.trim_start_matches(|c: char| c.is_ascii_digit())
                    .strip_prefix(". ")
            });
        match (bullet, units.last_mut()) {
            (None, Some((_, unit))) if open => {
                unit.push(' ');
                unit.push_str(l);
            }
            _ => units.push((n + 1, bullet.unwrap_or(l).trim().to_owned())),
        }
        open = true;
    }
    let bare = |unit: &str| {
        let plain = unit.replace(['*', '_'], "");
        let starts = forbids.find(&plain).is_some_and(|m| m.start() == 0);
        // The verb after the prohibition is what is forbidden: `never use`.
        let rest = forbids.replace_all(&plain, "\u{1}");
        let rest: Vec<&str> = rest.split_whitespace().collect();
        let left: Vec<&str> = rest
            .iter()
            .enumerate()
            .filter(|(i, w)| !(w.contains('\u{1}') || *i > 0 && rest[i - 1].contains('\u{1}')))
            .map(|(_, w)| *w)
            .collect();
        let sentences = plain.split(". ").filter(|s| !s.trim().is_empty());
        starts
            && !guides.is_match(&left.join(" "))
            && sentences.into_iter().all(|s| forbids.is_match(s))
            && !plain.contains([':', ';', '('])
    };
    let words = |unit: &str| -> Vec<String> {
        unit.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 3)
            .map(str::to_lowercase)
            .collect()
    };
    (0..units.len())
        .filter(|&i| {
            let (at, unit) = &units[i];
            // The line before or after may say what to do about the same thing.
            let beside = [i.checked_sub(1), Some(i + 1)]
                .into_iter()
                .flatten()
                .filter_map(|j| units.get(j))
                .filter(|(n, other)| n.abs_diff(*at) <= 2 && !forbids.is_match(other))
                .any(|(_, other)| {
                    let other = words(other);
                    words(unit).iter().any(|w| other.contains(w))
                });
            bare(unit) && !beside
        })
        .map(|i| units[i].clone())
        .collect()
}

/// The lines two files share, by their numbers in `second`. Short lines and headings are often
/// the same by chance.
pub(crate) fn shared(first: &str, second: &str) -> Vec<Numbered> {
    let telling = |l: &str| l.trim().chars().count() >= 20 && !l.trim().starts_with(['#', '|']);
    let known: Vec<&str> = first
        .lines()
        .map(str::trim)
        .filter(|l| telling(l))
        .collect();
    second
        .lines()
        .enumerate()
        .filter(|(_, l)| telling(l) && known.contains(&l.trim()))
        .map(|(n, l)| (n + 1, l.to_owned()))
        .collect()
}
