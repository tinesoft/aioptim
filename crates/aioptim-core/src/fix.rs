//! What to change, as data: enough to show it, apply it and undo it, or to brief a harness.

use serde::{Deserialize, Serialize};

use crate::model::estimate_tokens;
use crate::redact::{redact, redact_lines};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FixKind {
    /// A hook, script, lint rule or CI job.
    Check,
    /// A setting of the harness.
    Config,
    /// One line that says where to look.
    Pointer,
    /// Content loaded only when it is needed.
    Skill,
    /// One line that says what to do.
    Rule,
    /// Advice to the user; there is nothing to write.
    Habit,
}

impl FixKind {
    /// `pointer`, as JSON spells it.
    pub fn name(self) -> &'static str {
        match self {
            FixKind::Check => "check",
            FixKind::Config => "config",
            FixKind::Pointer => "pointer",
            FixKind::Skill => "skill",
            FixKind::Rule => "rule",
            FixKind::Habit => "habit",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Fix {
    pub kind: FixKind,
    /// The file to change, as shown: relative to the project, or from the home folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What to do, in a sentence.
    pub text: String,
    /// The changes of `edits`, as lines to show.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diff: Vec<LineChange>,
    /// Tokens added to every session (negative when removed).
    pub always_loaded: i64,
    /// The changes to write. Empty when aioptim can't write them: then there is a `brief`,
    /// or only advice.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Edit>,
    /// The task to hand to a harness, when the setup isn't one aioptim can change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// It changes something every project shares, so the user has to know.
    pub global: bool,
    /// The part of `always_loaded` that comes from loading a file that was there already. Only
    /// Claude Code didn't load it.
    #[serde(skip)]
    pub(crate) linked: i64,
}

/// One change to one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edit {
    /// Relative to the project; absolute for a file outside it, which every project shares.
    pub file: String,
    #[serde(flatten)]
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "change", rename_all = "kebab-case")]
pub enum Change {
    /// At the end of the section with this heading. Without that section, at the end of the
    /// file under a new `## heading`. Creates the file when it is missing.
    InsertUnder { heading: String, lines: Vec<String> },
    /// At the end of the file.
    Append { lines: Vec<String> },
    /// The lines from number `first` (from 1). When they are not `old` any more, the file has
    /// changed since: ask for the finding again. An empty `new` removes them. Line numbers are
    /// those of the file before any edit of the same fix.
    ReplaceLines {
        first: usize,
        old: Vec<String>,
        new: Vec<String>,
    },
    /// A new file. When it exists, don't touch it.
    CreateFile { text: String },
    /// In a JSON or TOML file, remove the key at this path.
    RemoveKey { path: Vec<String> },
    /// In a JSON or TOML file, set the key at this path to a string.
    SetKey { path: Vec<String>, value: String },
    /// In a JSON file, add a string to the list at this path, creating it if needed.
    AddToList { path: Vec<String>, value: String },
    /// In the front matter of a Markdown file, set a key.
    SetFrontMatter { key: String, value: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "change", content = "line", rename_all = "lowercase")]
pub enum LineChange {
    Add(String),
    Remove(String),
}

/// Lines of one change to show; a long one ends with how many are left.
const SHOWN: usize = 12;

impl Change {
    fn lines(&self) -> Vec<LineChange> {
        let add = |lines: &[String]| shown(lines).into_iter().map(LineChange::Add);
        match self {
            Change::InsertUnder { lines, .. } | Change::Append { lines } => add(lines).collect(),
            Change::ReplaceLines { old, new, .. } => shown(old)
                .into_iter()
                .map(LineChange::Remove)
                .chain(add(new))
                .collect(),
            Change::CreateFile { text } => {
                add(&text.lines().map(str::to_owned).collect::<Vec<_>>()).collect()
            }
            Change::RemoveKey { path } => vec![LineChange::Remove(key(path, "…"))],
            Change::SetKey { path, value } => vec![LineChange::Add(key(path, value))],
            Change::AddToList { path, value } => vec![LineChange::Add(key(path, value))],
            Change::SetFrontMatter { key, value } => {
                vec![LineChange::Add(format!("{key}: {value}"))]
            }
        }
    }
}

impl Change {
    /// The texts it writes or removes, each whole: a secret can span several lines.
    fn texts(&self) -> Vec<String> {
        match self {
            Change::InsertUnder { lines, .. } | Change::Append { lines } => vec![lines.join("\n")],
            Change::ReplaceLines { old, new, .. } => vec![old.join("\n"), new.join("\n")],
            Change::CreateFile { text } => vec![text.clone()],
            Change::RemoveKey { path } => vec![key(path, "")],
            Change::SetKey { path, value } | Change::AddToList { path, value } => {
                vec![key(path, value)]
            }
            Change::SetFrontMatter { key, value } => vec![format!("{key}: {value}")],
        }
    }
}

fn key(path: &[String], value: &str) -> String {
    format!("{}: {value}", path.join("."))
}

fn shown(lines: &[String]) -> Vec<String> {
    let mut out = lines.to_vec();
    if lines.len() > SHOWN {
        out.truncate(SHOWN - 1);
        out.push(format!("({} more lines)", lines.len() - SHOWN + 1));
    }
    out
}

impl Fix {
    /// A fix that says what to do, with nothing to write.
    pub(crate) fn new(kind: FixKind, text: impl Into<String>) -> Fix {
        Fix {
            kind,
            target: None,
            text: text.into(),
            diff: vec![],
            always_loaded: 0,
            edits: vec![],
            brief: None,
            global: false,
            linked: 0,
        }
    }

    pub(crate) fn target(mut self, file: impl Into<String>) -> Fix {
        self.target = Some(file.into());
        self
    }

    pub(crate) fn loads(mut self, tokens: i64) -> Fix {
        self.always_loaded = tokens;
        self
    }

    /// Adds a change to write. The first one names the target.
    pub(crate) fn edit(mut self, file: impl Into<String>, change: Change) -> Fix {
        let file = file.into();
        self.target.get_or_insert_with(|| file.clone());
        self.edits.push(Edit { file, change });
        self
    }

    /// One new line in an agent file.
    pub(crate) fn line(self, file: Option<&str>, heading: &str, line: String) -> Fix {
        let fix = self.loads(estimate_tokens(&line) as i64);
        match file {
            Some(file) => fix.edit(
                file,
                Change::InsertUnder {
                    heading: heading.to_owned(),
                    lines: vec![line],
                },
            ),
            None => Fix {
                diff: vec![LineChange::Add(line)],
                ..fix
            },
        }
    }

    /// The changes of `edits`, as lines to show.
    pub(crate) fn lines(&self) -> Vec<LineChange> {
        self.edits.iter().flat_map(|e| e.change.lines()).collect()
    }

    /// Fills what follows from the rest. A change whose text had to be redacted can't be
    /// written: it would put the redaction in the user's file.
    pub(crate) fn finish(mut self, title: &str, why: &str) -> Fix {
        if !self.edits.is_empty() {
            self.diff = self.lines();
        }
        self.text = redact(&self.text).into_owned();
        self.target = self.target.map(|t| redact(&t).into_owned());
        let texts = self.edits.iter().flat_map(|e| e.change.texts());
        let mut secret = texts.into_iter().any(|text| *redact(&text) != *text);
        // All that is added, then all that is removed: a secret can span several lines.
        for added in [true, false] {
            let mut side: Vec<&mut String> = (self.diff.iter_mut())
                .filter_map(|change| match change {
                    LineChange::Add(line) if added => Some(line),
                    LineChange::Remove(line) if !added => Some(line),
                    _ => None,
                })
                .collect();
            let text: Vec<&str> = side.iter().map(|l| l.as_str()).collect();
            let safe = redact_lines(&text.join("\n"));
            for (line, safe) in side.iter_mut().zip(safe) {
                secret |= safe != **line;
                **line = safe;
            }
        }
        if secret {
            self.edits.clear();
        }
        if self.edits.is_empty() && self.kind != FixKind::Habit {
            let lines: Vec<&str> = (self.diff.iter())
                .filter_map(|l| match l {
                    LineChange::Add(l) => Some(l.as_str()),
                    LineChange::Remove(_) => None,
                })
                .collect();
            let line = match (secret, lines.is_empty()) {
                (false, false) => format!(
                    "\n\nAdd this to the project's agent file:\n\n{}",
                    lines.join("\n")
                ),
                _ => String::new(),
            };
            self.brief = Some(format!("{title}.\n\n{why}\n\n{}{line}", self.text));
        }
        self
    }
}
