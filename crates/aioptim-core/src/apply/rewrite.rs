//! Makes the edits of a fix in the text of a file. Only what an edit names changes: the line
//! endings, the order of keys, the comments and the missing last newline stay as they are.

use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use jsonc_parser::ParseOptions;

use crate::fix::Change;
use crate::setup::text::fences;

/// Why an edit can't be made.
#[derive(Debug)]
pub(super) enum Problem {
    /// The file isn't as it was when the fix was made.
    Changed,
    /// It can't be read as what it should be, such as JSON.
    Unreadable(String),
}

type Rewritten = Result<String, Problem>;

/// `text` (`None` when the file is missing) with `changes` made. `toml` says how to read keys.
pub(super) fn rewrite(text: Option<&str>, toml: bool, changes: &[&Change]) -> Rewritten {
    let mut file = File::read(text);
    // Line numbers are those of the file before any change, so start from the end.
    let mut replaced: Vec<_> = changes
        .iter()
        .filter_map(|c| match c {
            Change::ReplaceLines { first, old, new } => Some((*first, old, new)),
            _ => None,
        })
        .collect();
    replaced.sort_by_key(|(first, ..)| std::cmp::Reverse(*first));
    for (first, old, new) in replaced {
        file.replace(first, old, new)?;
    }
    let mut created = text.is_some();
    for change in changes {
        match change {
            Change::ReplaceLines { .. } => {}
            Change::InsertUnder { heading, lines } => file.insert_under(heading, lines),
            Change::Append { lines } => file.append(lines),
            Change::CreateFile { text } => {
                if created {
                    return Err(Problem::Changed);
                }
                file = File::read(Some(text));
            }
            Change::SetFrontMatter { key, value } => file.front_matter(key, value),
            Change::RemoveKey { path } if toml => file.remove_toml(path)?,
            Change::SetKey { path, value } if toml => file.set_toml(path, value)?,
            Change::RemoveKey { path } => file.json(path, |parent, key| {
                parent.get(key).ok_or(Problem::Changed)?.remove();
                Ok(())
            })?,
            Change::SetKey { path, value } => file.json(path, |parent, key| {
                let value = CstInputValue::String(value.clone());
                match parent.get(key) {
                    Some(old) => old.set_value(value),
                    None => drop(parent.append(key, value)),
                }
                Ok(())
            })?,
            Change::AddToList { path, value } => file.json(path, |parent, key| {
                let list = parent
                    .array_value_or_create(key)
                    .ok_or_else(|| Problem::Unreadable(format!("`{key}` isn't a list")))?;
                let there = |e: &jsonc_parser::cst::CstNode| {
                    let text = e.as_string_lit().and_then(|s| s.decoded_value().ok());
                    text.as_deref() == Some(value)
                };
                if !list.elements().iter().any(there) {
                    list.append(CstInputValue::String(value.clone()));
                }
                Ok(())
            })?,
        }
        created = true;
    }
    Ok(file.text())
}

/// The byte order mark.
const BOM: char = '\u{feff}';

/// A file as lines without their ends, and how it ends them.
struct File {
    bom: bool,
    /// Each line, and whether it ends with `\r\n`.
    lines: Vec<(String, bool)>,
    /// What a new line gets.
    crlf: bool,
    /// Whether the last line ends too.
    ended: bool,
}

impl File {
    fn read(text: Option<&str>) -> File {
        let text = text.unwrap_or_default();
        let (bom, text) = match text.strip_prefix(BOM) {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let lines: Vec<(String, bool)> = text
            .split_inclusive('\n')
            .map(|l| {
                let line = l.strip_suffix('\n').unwrap_or(l);
                match line.strip_suffix('\r') {
                    Some(line) if l.ends_with('\n') => (line.to_owned(), true),
                    _ => (line.to_owned(), false),
                }
            })
            .collect();
        let crlf = lines.iter().filter(|(_, crlf)| *crlf).count();
        File {
            bom,
            crlf: crlf * 2 > lines.len(),
            ended: text.is_empty() || text.ends_with('\n'),
            lines,
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        if self.bom {
            out.push(BOM);
        }
        for (n, (line, crlf)) in self.lines.iter().enumerate() {
            out.push_str(line);
            if self.ended || n + 1 < self.lines.len() {
                out.push_str(if *crlf { "\r\n" } else { "\n" });
            }
        }
        out
    }

    fn put(&mut self, at: usize, lines: impl IntoIterator<Item = String>) {
        // The last line had no end to keep; now that another one follows, it gets one.
        if !self.ended && at == self.lines.len() {
            if let Some(last) = self.lines.last_mut() {
                last.1 = self.crlf;
            }
        }
        let crlf = self.crlf;
        self.lines
            .splice(at..at, lines.into_iter().map(|l| (l, crlf)));
    }

    fn replace(&mut self, first: usize, old: &[String], new: &[String]) -> Result<(), Problem> {
        let from = first.checked_sub(1).ok_or(Problem::Changed)?;
        // A rule reads the mark as part of the first line; here it is kept apart.
        let plain = |line: &String| line.trim_start_matches(BOM).to_owned();
        let there = self.lines.get(from..from + old.len());
        if !there.is_some_and(|l| l.iter().map(|(l, _)| l.clone()).eq(old.iter().map(plain))) {
            return Err(Problem::Changed);
        }
        self.lines.drain(from..from + old.len());
        self.put(from, new.iter().map(plain));
        Ok(())
    }

    fn append(&mut self, lines: &[String]) {
        self.put(self.lines.len(), lines.iter().cloned());
    }

    fn says(&self, line: &str) -> bool {
        let plain = |l: &str| l.trim().trim_start_matches(['-', '*', ' ']).to_owned();
        self.lines.iter().any(|(l, _)| plain(l) == plain(line))
    }

    fn insert_under(&mut self, heading: &str, lines: &[String]) {
        let mut lines: Vec<String> = lines.iter().filter(|l| !self.says(l)).cloned().collect();
        if lines.is_empty() {
            return;
        }
        let all: Vec<&str> = self.lines.iter().map(|(l, _)| l.as_str()).collect();
        let fenced = fences(&all.join("\n"));
        let title = |n: usize| {
            let text = all[n].trim_start_matches('#');
            (!fenced[n] && text.len() < all[n].len() && text.starts_with(' ')).then(|| text.trim())
        };
        let found = (0..all.len())
            .find(|n| title(*n).is_some_and(|t| t.eq_ignore_ascii_case(heading.trim())));
        let Some(start) = found else {
            let gap = all.last().is_some_and(|l| !l.trim().is_empty());
            let mut new = vec![String::new(); usize::from(gap)];
            new.extend([format!("## {heading}"), String::new()]);
            new.append(&mut lines);
            return self.put(self.lines.len(), new);
        };
        let end = (start + 1..all.len())
            .find(|n| title(*n).is_some())
            .unwrap_or(all.len());
        let last = (start..end)
            .rev()
            .find(|n| !all[*n].trim().is_empty())
            .unwrap_or(start);
        let marker = ["- ", "* "].into_iter().find(|m| all[last].starts_with(m));
        if let Some(marker) = marker {
            for line in &mut lines {
                line.insert_str(0, marker);
            }
        } else if last == start || fenced[last] || all[last].trim_start().starts_with('|') {
            lines.insert(0, String::new());
        }
        self.put(last + 1, lines);
    }

    fn front_matter(&mut self, key: &str, value: &str) {
        let line = format!("{key}: {value}");
        let fence = |l: &(String, bool)| l.0.trim_end() == "---";
        let end = match self.lines.first() {
            Some(first) if fence(first) => self.lines.iter().skip(1).position(fence),
            _ => None,
        };
        let Some(end) = end.map(|n| n + 1) else {
            return self.put(0, ["---".to_owned(), line, "---".to_owned()]);
        };
        let old = self.lines[1..end]
            .iter()
            .position(|(l, _)| l.split_once(':').is_some_and(|(k, _)| k == key));
        match old {
            Some(n) => self.lines[n + 1].0 = line,
            None => self.put(end, [line]),
        }
    }

    /// Takes over a text that a parser wrote, which may end new lines its own way.
    fn reread(&mut self, text: &str) {
        let new = File::read(Some(text));
        self.lines = new.lines;
        if self.crlf {
            let last = self.lines.len();
            for (n, line) in self.lines.iter_mut().enumerate() {
                line.1 = new.ended || n + 1 < last;
            }
        }
        self.ended = new.ended;
    }

    /// The text without its byte order mark, which no parser takes.
    fn body(&self) -> String {
        let text = self.text();
        text.trim_start_matches(BOM).to_owned()
    }

    /// Runs `change` on the object that holds the last key of `path`, and that key.
    fn json(
        &mut self,
        path: &[String],
        change: impl FnOnce(&CstObject, &str) -> Result<(), Problem>,
    ) -> Result<(), Problem> {
        let mut text = self.body();
        if text.trim().is_empty() {
            text = "{}\n".to_owned();
        }
        let root = CstRootNode::parse(&text, &ParseOptions::default())
            .map_err(|e| Problem::Unreadable(format!("it isn't valid JSON ({e})")))?;
        let object = |found: Option<CstObject>, name: &str| {
            found.ok_or_else(|| Problem::Unreadable(format!("{name} isn't an object")))
        };
        let (key, parents) = path.split_last().ok_or(Problem::Changed)?;
        let mut at = object(root.object_value(), "it")?;
        for name in parents {
            at = object(at.object_value_or_create(name), &format!("`{name}`"))?;
        }
        change(&at, key)?;
        self.reread(&root.to_string());
        Ok(())
    }

    fn toml(&self) -> Result<toml_edit::DocumentMut, Problem> {
        self.body()
            .parse()
            .map_err(|_| Problem::Unreadable("it isn't valid TOML".to_owned()))
    }

    fn remove_toml(&mut self, path: &[String]) -> Result<(), Problem> {
        let mut doc = self.toml()?;
        let (key, parents) = path.split_last().ok_or(Problem::Changed)?;
        let mut at: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for name in parents {
            at = at
                .get_mut(name)
                .and_then(|i| i.as_table_like_mut())
                .ok_or(Problem::Changed)?;
        }
        at.remove(key).ok_or(Problem::Changed)?;
        self.reread(&doc.to_string());
        Ok(())
    }

    fn set_toml(&mut self, path: &[String], value: &str) -> Result<(), Problem> {
        let mut doc = self.toml()?;
        let (key, parents) = path.split_last().ok_or(Problem::Changed)?;
        let mut at: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for name in parents {
            at = at
                .entry(name)
                .or_insert(toml_edit::table())
                .as_table_like_mut()
                .ok_or_else(|| Problem::Unreadable(format!("`{name}` isn't a table")))?;
        }
        at.insert(key, toml_edit::value(value));
        self.reread(&doc.to_string());
        Ok(())
    }
}
