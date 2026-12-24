//! Aider (`aid`): one Markdown file per project, inside the project, with all its sessions.
//!
//! See `.scratch/aioptim/research/harness-store-aider.md`. Aider has no store of its own, and a
//! search of the home folder would be slow. So its file is looked for in the current folder and in
//! the projects other sessions were in.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Duration, Local, NaiveDateTime, TimeZone, Utc};
use regex::Regex;

use super::events::Events;
use super::{Adapter, ReadFile, StoreFile};
use crate::model::{Call, HarnessId, Outcome, Replaced, Session, ToolCall, ToolKind, Usage};
use crate::Env;

pub(crate) struct Aider;

const HISTORY: &str = ".aider.chat.history.md";
const CONFIG: &str = ".aider.conf.yml";

impl Adapter for Aider {
    fn harness(&self) -> HarnessId {
        HarnessId::Aid
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let files = self.discover(env).into_iter();
        files.map(|f| f.path).collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        self.in_projects(env, &[env.cwd().to_owned()])
    }

    fn in_projects(&self, env: &Env, projects: &[PathBuf]) -> Vec<StoreFile> {
        let mut files = BTreeSet::new();
        let mut names = vec![PathBuf::from(HISTORY)];
        for moved in moved(env) {
            // A relative one is somewhere else for each project.
            if moved.is_absolute() {
                files.insert(moved);
            } else {
                names.push(moved);
            }
        }
        // Aider writes at the root of the repo, whatever folder in it it runs in.
        let folders: BTreeSet<&Path> = projects.iter().flat_map(|p| p.ancestors()).collect();
        for folder in folders {
            files.extend(names.iter().map(|name| folder.join(name)));
        }
        files.retain(|f| f.is_file());
        files.into_iter().map(StoreFile::file).collect()
    }

    fn read(&self, file: &StoreFile, _: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let bytes = match fs::read(&file.path) {
            Ok(bytes) => bytes,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        // The last thing written belongs to the last session.
        let written = fs::metadata(&file.path).and_then(|m| m.modified()).ok();
        ReadFile {
            sessions: sessions(
                &String::from_utf8_lossy(&bytes),
                &file.path,
                written.map(DateTime::from),
            ),
            warnings: vec![],
        }
    }
}

/// Where the user told Aider to write instead.
fn moved(env: &Env) -> Vec<PathBuf> {
    let config = fs::read_to_string(env.home().join(CONFIG)).unwrap_or_default();
    let line = config
        .lines()
        .find_map(|l| l.strip_prefix("chat-history-file:"));
    let value = line.map(|l| l.split(" #").next().unwrap_or(l).trim());
    let value = value.map(|v| v.trim_matches(['"', '\'']));
    let all = env.var("AIDER_CHAT_HISTORY_FILE").into_iter().chain(value);
    all.filter(|v| !v.is_empty())
        .map(|v| match v.strip_prefix("~/") {
            Some(rest) => env.home().join(rest),
            None => PathBuf::from(v),
        })
        .collect()
}

/// When a session started, for the line that starts one. Aider writes the local time, and no zone.
fn started(line: &str) -> Option<DateTime<Utc>> {
    let time = line.strip_prefix("# aider chat started at ")?;
    let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()?;
    let time = Local.from_local_datetime(&time).earliest()?;
    Some(time.with_timezone(&Utc))
}

fn sessions(text: &str, path: &Path, written: Option<DateTime<Utc>>) -> Vec<Session> {
    // A file the user moved doesn't say which project a session was in.
    let project = path.ends_with(HISTORY).then(|| path.parent()).flatten();
    let file = &blake3::hash(path.to_string_lossy().as_bytes()).to_hex()[..16];
    let mut seen: HashMap<DateTime<Utc>, u32> = HashMap::new();
    let mut readers: Vec<Reader> = vec![];
    for line in text.lines() {
        if let Some(ts) = started(line.trim_end()) {
            readers.push(Reader::new(ts, project));
        } else if let Some(reader) = readers.last_mut() {
            reader.line(line);
        }
    }
    let last = readers.len();
    let mut out = vec![];
    for (n, mut reader) in readers.into_iter().enumerate() {
        reader.prompt();
        let ts = reader.started;
        // When a session ended isn't recorded. A file that was copied is newer than all of them.
        let end = written.filter(|w| n + 1 == last && *w - ts < Duration::days(1));
        reader.events.seen(end);
        let again = seen.entry(ts).or_default();
        *again += 1;
        let mut id = format!("{file}-{}", ts.format("%Y%m%dT%H%M%S"));
        if *again > 1 {
            id.push_str(&format!("-{again}"));
        }
        let project = project.map(Path::to_owned);
        out.extend(
            reader
                .events
                .session(HarnessId::Aid, id, project, None, None),
        );
    }
    out
}

/// A change the model wrote in its reply: the file, and the texts before and after.
#[derive(Default)]
struct Block {
    file: String,
    old: Vec<String>,
    new: Vec<String>,
}

enum Within {
    Reply,
    Old,
    New,
}

struct Reader {
    started: DateTime<Utc>,
    events: Events,
    project: Option<PathBuf>,
    model: String,
    /// The lines of the prompt being read.
    said: Vec<String>,
    within: Within,
    /// The changes since the last call began.
    blocks: Vec<Block>,
    /// The last line that can name a file.
    name: String,
}

impl Reader {
    fn new(started: DateTime<Utc>, project: Option<&Path>) -> Self {
        let mut events = Events::default();
        events.seen(Some(started));
        Reader {
            started,
            events,
            project: project.map(Path::to_owned),
            model: String::new(),
            said: vec![],
            within: Within::Reply,
            blocks: vec![],
            name: String::new(),
        }
    }

    fn line(&mut self, line: &str) {
        // The model's own titles look the same, without the two spaces Aider ends its lines with.
        if let Some(said) = line.strip_prefix("#### ").filter(|l| l.ends_with("  ")) {
            self.within = Within::Reply;
            self.said.push(said.trim_end().to_owned());
            return;
        }
        self.prompt();
        // A reply that was cut short can end inside a change.
        if line.starts_with("> Tokens: ") || (line.starts_with("> ") && line.ends_with("  ")) {
            self.within = Within::Reply;
        }
        match self.within {
            Within::Old if line.trim_end() == "=======" => self.within = Within::New,
            Within::New if line.starts_with(">>>>>>> REPLACE") => self.within = Within::Reply,
            Within::Old | Within::New => {
                if let Some(block) = self.blocks.last_mut() {
                    let side = match self.within {
                        Within::Old => &mut block.old,
                        _ => &mut block.new,
                    };
                    side.push(line.to_owned());
                }
            }
            Within::Reply => match line.strip_prefix('>') {
                Some(note) => self.note(note.trim()),
                None if line.trim().is_empty() => {}
                None => self.reply(line.trim_end()),
            },
        }
    }

    /// Records what the user said, once it is whole.
    fn prompt(&mut self) {
        let said = std::mem::take(&mut self.said).join("\n");
        let command = said.split_whitespace().next().unwrap_or_default();
        match command {
            // They empty the context.
            "/clear" | "/reset" => self.events.compaction(None),
            "/ask" | "/code" | "/architect" | "/context" => {
                let text = said.trim_start().strip_prefix(command);
                self.events.prompt(text.unwrap_or_default(), None);
            }
            "<blank>" => {}
            _ if command.starts_with(['/', '!']) => {}
            _ => self.events.prompt(&said, None),
        }
    }

    /// The call a reply or its tokens belong to. The tokens come last.
    fn call(&mut self) -> Option<&mut Call> {
        let open = self.events.open_call();
        if open.is_none_or(|call| call.usage.is_some()) {
            self.blocks.clear();
            self.events.call(Call {
                model: self.model.clone(),
                ..Call::default()
            });
        }
        self.events.open_call()
    }

    /// A line the model wrote.
    fn reply(&mut self, line: &str) {
        self.call();
        if line.starts_with("<<<<<<< SEARCH") {
            self.within = Within::Old;
            self.blocks.push(Block {
                file: self.name.clone(),
                ..Block::default()
            });
        } else if !line.starts_with("```") {
            // The name is in the line before the block, or before the fence around it.
            self.name = line.trim_matches(['`', '*', '#', ':', ' ']).to_owned();
        }
    }

    /// A line Aider wrote.
    fn note(&mut self, note: &str) {
        if let Some(model) = model(note) {
            self.model = model.to_owned();
        } else if let Some(usage) = usage(note) {
            if let Some(call) = self.call() {
                call.usage = Some(usage);
            }
        } else if let Some(file) = note.strip_prefix("Applied edit to ") {
            let mut tool = ToolCall::new("edit", ToolKind::Edit);
            tool.about(Some(file), self.project.as_deref());
            tool.outcome = Outcome::Ok;
            let own = self.blocks.iter().filter(|b| b.file == file);
            tool.replaced = own
                .map(|b| Replaced::new(&b.old.join("\n"), &b.new.join("\n")))
                .collect();
            self.events.ask(None, tool);
        } else if let Some(command) = note.strip_prefix("Running ") {
            // One the model asked for. How it ended isn't recorded.
            let mut tool = ToolCall::new("run", ToolKind::Shell);
            tool.command = Some(command.to_owned());
            self.events.ask(None, tool);
        }
    }
}

/// The model Aider says it uses, which it says again when it changes.
fn model(note: &str) -> Option<&str> {
    let kinds = ["Main model: ", "Model: ", "Models: "];
    let rest = kinds.iter().find_map(|k| note.strip_prefix(k))?;
    let (model, _) = rest.split_once(" with ")?;
    Some(model.trim_end_matches('⚡'))
}

/// The tokens of a message, which Aider rounds: `Tokens: 11k sent, 5.0k cache hit, 2.1k received.`
fn usage(note: &str) -> Option<Usage> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"([\d.,]*\d)(k?) (sent|cache write|cache hit|cached|received)\b")
            .expect("a valid pattern")
    });
    let note = note.strip_prefix("Tokens: ")?;
    let mut usage = Usage::default();
    for found in re.captures_iter(note) {
        let number: f64 = found[1].replace(',', "").parse().ok()?;
        let thousands = if found[2].is_empty() { 1.0 } else { 1000.0 };
        let number = (number * thousands).round() as u64;
        match &found[3] {
            "sent" => usage.input = number,
            "cache write" => usage.cache_write = number,
            "received" => usage.output = number,
            _ => usage.cache_read = number,
        }
    }
    usage.input = usage.input.saturating_sub(usage.cache_write);
    // Most providers count the cached ones in what was sent, and some don't. Nothing says which,
    // but there can't be more of them than were sent.
    if usage.cache_read <= usage.input {
        usage.input -= usage.cache_read;
    }
    Some(usage)
}
