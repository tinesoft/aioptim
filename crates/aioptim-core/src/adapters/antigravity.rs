//! Antigravity (`agy`): one SQLite database per conversation in `~/.gemini/<app>/conversations`,
//! for the CLI, the desktop app and the IDE. What its rows hold is protobuf.
//!
//! See `.scratch/aioptim/research/harness-store-antigravity.md`. Antigravity is closed source: the
//! numbers of the fields come from other tools that read these databases, the names of the tools and
//! of what they are given from its documentation. Older conversations are encrypted `.pb` files,
//! which are never read.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde_json::Value;

use super::common::{entries, open_db, parse_ts, str_at, uri_path, ParseErrors};
use super::events::Events;
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    Call, Event, HarnessId, LineRange, Outcome, Replaced, Session, ToolCall, ToolKind, Usage,
};
use crate::Env;

type Time = Option<DateTime<Utc>>;

pub(crate) struct Antigravity;

/// The CLI, the desktop app, the IDE before it moved to the app's folder, and `agy acp`.
const APPS: [&str; 4] = [
    "antigravity-cli",
    "antigravity",
    "antigravity-ide",
    "antigravity-acp",
];

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

impl Adapter for Antigravity {
    fn harness(&self) -> HarnessId {
        HarnessId::Agy
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let folder = |app| env.home().join(".gemini").join(app).join("conversations");
        APPS.map(folder).to_vec()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let mut files = vec![];
        for store in self.stores(env) {
            let (databases, others): (Vec<_>, Vec<_>) = entries(&store)
                .into_iter()
                .partition(|path| has_extension(path, "db"));
            files.extend(databases.into_iter().map(StoreFile::sqlite));
            // One stands for all of them in the warning.
            let encrypted = others
                .into_iter()
                .find(|path| has_extension(path, "pb") && !path.with_extension("db").exists());
            files.extend(encrypted.map(StoreFile::file));
        }
        files
    }

    fn read(&self, file: &StoreFile, from: &Path, _: Option<&HashSet<&str>>) -> ReadFile {
        let mut out = ReadFile::default();
        let unknown = |what: String| AdapterWarning::UnknownFormat { what };
        if !file.sqlite {
            let what = "conversations of older versions (.pb) are encrypted";
            out.warnings.push(unknown(what.to_owned()));
            return out;
        }
        let (tables, conn) = match open_db(from) {
            Ok(opened) => opened,
            Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
        };
        if tables.is_empty() {
            // What some versions leave behind for a deleted conversation.
            return out;
        }
        if !tables.contains("steps") {
            out.warnings.push(unknown("no steps table".to_owned()));
            return out;
        }
        let mut errors = ParseErrors::default();
        match conversation(&conn, &tables, &file.path, &mut errors) {
            Ok(session) => out.sessions.extend(session),
            Err(e) => out.warnings.push(unknown(format!("steps table: {e}"))),
        }
        out.warnings.extend(errors.warning());
        out
    }
}

/// A protobuf message: the number of each field with its value.
#[derive(Default)]
struct Message<'a>(Vec<(u64, Field<'a>)>);

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

impl<'a> Message<'a> {
    /// `None` when these bytes are no message.
    fn parse(mut data: &'a [u8]) -> Option<Self> {
        let mut fields = vec![];
        while !data.is_empty() {
            let tag = varint(&mut data)?;
            let length = match tag & 7 {
                0 => {
                    fields.push((tag >> 3, Field::Number(varint(&mut data)?)));
                    continue;
                }
                1 => 8,
                2 => usize::try_from(varint(&mut data)?).ok()?,
                5 => 4,
                _ => return None,
            };
            let (bytes, rest) = data.split_at_checked(length)?;
            data = rest;
            if tag & 7 == 2 {
                fields.push((tag >> 3, Field::Bytes(bytes)));
            }
        }
        Some(Message(fields))
    }

    fn all(&self, field: u64) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |(n, value)| match value {
            Field::Bytes(bytes) if *n == field => Some(*bytes),
            _ => None,
        })
    }

    /// The message in a field: an empty one when there is none.
    fn at(&self, field: u64) -> Message<'a> {
        let first = self.all(field).next();
        first.and_then(Message::parse).unwrap_or_default()
    }

    fn text(&self, field: u64) -> Option<&'a str> {
        let text = std::str::from_utf8(self.all(field).next()?).ok()?;
        (!text.is_empty()).then_some(text)
    }

    fn number(&self, field: u64) -> Option<u64> {
        self.0.iter().find_map(|(n, value)| match value {
            Field::Number(number) if *n == field => Some(*number),
            _ => None,
        })
    }

    fn flag(&self, field: u64) -> bool {
        self.number(field).is_some_and(|n| n != 0)
    }

    /// A time: seconds and nanoseconds, or text.
    fn time(&self, field: u64) -> Time {
        if let Some(ts) = self.text(field).and_then(parse_ts) {
            return Some(ts);
        }
        let time = self.at(field);
        let seconds = i64::try_from(time.number(1)?).ok()?;
        let nanos = u32::try_from(time.number(2).unwrap_or(0)).ok()?;
        DateTime::from_timestamp(seconds, nanos)
    }
}

/// The tokens of `ModelUsageStats`. The input is what the cache didn't have.
fn usage(stats: &Message) -> Option<Usage> {
    let tokens = |field| stats.number(field).unwrap_or(0);
    let usage = Usage {
        input: tokens(2),
        // What it thought and what it answered, or both in one.
        output: stats.number(3).unwrap_or(tokens(9) + tokens(10)),
        cache_read: tokens(5),
        cache_write: tokens(4),
        cache_write_1h: 0,
    };
    (usage != Usage::default()).then_some(usage)
}

/// The model as its maker names it: `gemini-3.1-pro-high` says how much it thinks too. Some
/// versions give an internal name, and the real one only for people: `Gemini 3.1 Pro (High)`.
fn model(id: Option<&str>, shown: Option<&str>) -> String {
    let internal = |id: &&str| id.starts_with("MODEL_") || id.ends_with("-default");
    let mut name = match (id.filter(|id| !internal(id)), shown) {
        (Some(id), _) => id.to_owned(),
        (None, Some(shown)) if !shown.starts_with("MODEL_") => {
            let name = shown.split('(').next().unwrap_or(shown).trim();
            let name = name.to_lowercase().replace(' ', "-");
            match name.starts_with("claude") {
                true => name.replace('.', "-"),
                false => name,
            }
        }
        _ => return String::new(),
    };
    for effort in ["-high", "-medium", "-low", "-agent", "-thinking"] {
        if let Some(plain) = name.strip_suffix(effort) {
            name.truncate(plain.len());
            break;
        }
    }
    name
}

/// One answer of the model, and the steps it led to.
struct Generation {
    call: Call,
    /// What attempts that failed used.
    failed: Vec<Usage>,
}

/// The answers by their first step, and every step that is part of one.
#[derive(Default)]
struct Generations {
    by_step: BTreeMap<i64, Vec<Generation>>,
    steps: HashSet<i64>,
}

fn bytes(value: ValueRef<'_>) -> &[u8] {
    value.as_bytes_or_null().ok().flatten().unwrap_or_default()
}

fn generations(conn: &Connection, errors: &mut ParseErrors) -> rusqlite::Result<Generations> {
    let mut out = Generations::default();
    let mut seen = HashSet::new();
    let mut query = conn.prepare("SELECT idx, data FROM gen_metadata ORDER BY idx")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let Some(answer) = Message::parse(bytes(row.get_ref(1)?)) else {
            let idx: i64 = row.get(0)?;
            errors.add(|| format!("answer {idx} is no message"));
            continue;
        };
        let chat = answer.at(1);
        let stats = chat.at(4);
        let id = stats.text(11).map(str::to_owned);
        if id.as_ref().is_some_and(|id| !seen.insert(id.clone())) {
            continue;
        }
        let mut steps = vec![];
        for mut packed in answer.all(2) {
            while let Some(step) = varint(&mut packed) {
                steps.extend(i64::try_from(step));
            }
        }
        let attempts = chat.all(17).filter_map(Message::parse);
        let generation = Generation {
            call: Call {
                id,
                ts: chat.at(9).time(4),
                model: model(chat.text(19), chat.text(21)),
                usage: usage(&stats),
            },
            // The one that worked has no reason to try again, and repeats the usage.
            failed: attempts
                .filter(|attempt| attempt.flag(5))
                .filter_map(|attempt| usage(&attempt.at(2)))
                .collect(),
        };
        // Without steps, it goes to the end.
        let first = steps.first().copied().unwrap_or(i64::MAX);
        out.by_step.entry(first).or_default().push(generation);
        out.steps.extend(steps);
    }
    Ok(out)
}

/// The folder of a conversation, and the one that started it.
fn about(conn: &Connection) -> rusqlite::Result<(Option<PathBuf>, Option<String>)> {
    let mut query = conn.prepare("SELECT data FROM trajectory_metadata_blob")?;
    let mut rows = query.query([])?;
    let (mut project, mut parent) = (None, None);
    while let Some(row) = rows.next()? {
        let about = Message::parse(bytes(row.get_ref(0)?)).unwrap_or_default();
        let folder = about.at(1);
        let uris = [folder.text(1), folder.text(2), about.text(7)];
        project = project.or_else(|| uris.into_iter().flatten().find_map(uri_path));
        // A fork and a copy to compare two models name one too, but the user goes on in them.
        let subagent = about.at(8);
        let copy = subagent.flag(11) || about.flag(16);
        if !subagent.0.is_empty() && !copy {
            parent = parent.or(about.text(5).map(str::to_owned));
        }
    }
    Ok((project, parent))
}

// The kinds of steps that are no tool.
const PROMPT: i64 = 14;
const ANSWER: i64 = 15;
const ERROR: i64 = 17;
const SUMMARY: i64 = 23;

fn conversation(
    conn: &Connection,
    tables: &HashSet<String>,
    path: &Path,
    errors: &mut ParseErrors,
) -> rusqlite::Result<Option<Session>> {
    let mut answers = match tables.contains("gen_metadata") {
        true => generations(conn, errors)?,
        false => Generations::default(),
    };
    let (mut project, parent) = match tables.contains("trajectory_metadata_blob") {
        true => about(conn)?,
        false => (None, None),
    };
    if project.is_none() {
        // `agy acp` writes it next to the conversation.
        let meta = fs::read(path.with_extension("meta")).unwrap_or_default();
        let meta: Value = serde_json::from_slice(&meta).unwrap_or_default();
        project = str_at(&meta, "cwd").map(PathBuf::from);
    }
    let mut events = Events::default();
    let mut last_model = String::new();
    let mut query = conn
        .prepare("SELECT idx, step_type, status, metadata, step_payload FROM steps ORDER BY idx")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let (idx, kind): (i64, i64) = (row.get(0)?, row.get(1)?);
        let status: Option<i64> = row.get(2)?;
        let parsed =
            Message::parse(bytes(row.get_ref(3)?)).zip(Message::parse(bytes(row.get_ref(4)?)));
        let Some((mut meta, payload)) = parsed else {
            errors.add(|| format!("step {idx} is no message"));
            continue;
        };
        if meta.0.is_empty() {
            meta = payload.at(5);
        }
        let ts = meta.time(1);
        events.seen(ts);
        events.seen(meta.time(8));
        while let Some(first) = answers.by_step.first_entry().filter(|e| *e.key() <= idx) {
            for mut generation in first.remove() {
                // An answer has the time it ended in its own step.
                let ended = meta.time(7).filter(|_| kind == ANSWER);
                generation.call.ts = ended.or(generation.call.ts).or(ts);
                answer(&mut events, generation, &mut last_model);
            }
        }
        match kind {
            PROMPT => {
                let prompt = payload.at(19);
                match prompt.text(2).or(prompt.text(1)) {
                    Some(text) => events.prompt(text, ts),
                    // An image alone.
                    None => events.list.push(Event::Prompt { ts, text: None }),
                }
            }
            // The user stopped it, or its tokens are not written yet.
            ANSWER if !answers.steps.contains(&idx) => events.call(Call {
                ts,
                model: last_model.clone(),
                ..Call::default()
            }),
            ERROR => {
                let error = payload.at(24).at(3);
                if error.text(2) == Some("RESOURCE_EXHAUSTED") || error.number(7) == Some(429) {
                    events.list.push(Event::LimitReached { ts });
                }
            }
            SUMMARY => {
                events.compaction(ts);
                if let Some(usage) = usage(&meta.at(9)) {
                    let by = meta.at(24);
                    let named = Some(model(by.text(8), by.text(20))).filter(|m| !m.is_empty());
                    let model = named.unwrap_or_else(|| last_model.clone());
                    events.list.push(Event::Total { model, usage });
                }
            }
            _ => {}
        }
        let asked: Vec<_> = meta.all(4).filter_map(Message::parse).collect();
        for ask in &asked {
            let Some(mut tool) = tool(ask, project.as_deref()) else {
                continue;
            };
            // Without a start, the time it took would have the wait for the user in it.
            tool.started = meta.time(32).or(ts);
            let ended = meta.time(8).filter(|_| meta.time(32).is_some());
            result(&mut tool, status, &payload, ask, ended);
            events.ask(ask.text(1), tool);
        }
    }
    for generation in answers.by_step.into_values().flatten() {
        answer(&mut events, generation, &mut last_model);
    }
    let id = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(events.session(HarnessId::Agy, id.into_owned(), project, None, parent))
}

fn answer(events: &mut Events, generation: Generation, last_model: &mut String) {
    let Generation { call, failed } = generation;
    let model = call.model.clone();
    events.seen(call.ts);
    events.call(call);
    let failed = failed.into_iter().map(|usage| Event::Total {
        model: model.clone(),
        usage,
    });
    events.list.extend(failed);
    if !model.is_empty() {
        *last_model = model;
    }
}

/// The names before 2026-10 are there too: `view_file`, `write_to_file`, `replace_file_content`.
fn kind(name: &str) -> ToolKind {
    match name {
        "read_file" | "view_file" => ToolKind::Read,
        "grep_search" | "search_directory" | "find_by_name" | "find_file" | "list_dir"
        | "list_directory" => ToolKind::Search,
        "edit_file"
        | "write_file"
        | "create_file"
        | "write_to_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "sed_file" => ToolKind::Edit,
        "run_command" => ToolKind::Shell,
        "invoke_subagent" | "start_subagent" => ToolKind::Subagent,
        "call_mcp_tool" => ToolKind::Mcp,
        _ if name.starts_with("mcp_") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn tool(ask: &Message, cwd: Option<&Path>) -> Option<ToolCall> {
    let name = ask.text(2)?;
    let args: Value = ask
        .text(3)
        .and_then(|args| serde_json::from_str(args).ok())
        .unwrap_or_default();
    let mut tool = ToolCall::new(name, kind(name));
    let server = str_at(&args, "ServerName").zip(str_at(&args, "ToolName"));
    if let (ToolKind::Mcp, Some((server, called))) = (tool.kind, server) {
        tool.name = format!("mcp__{server}__{called}");
    }
    let file = ["Path", "AbsolutePath", "TargetFile", "target_file"];
    tool.about(file.iter().find_map(|key| str_at(&args, key)), cwd);
    match tool.kind {
        ToolKind::Read => {
            let line = |key| args.get(key).and_then(Value::as_u64);
            tool.range = match (line("StartLine"), line("EndLine")) {
                (None, None) => LineRange::Whole,
                (from, to) => LineRange::Lines(from.unwrap_or(1), to.unwrap_or(u64::MAX)),
            };
            if line("ByteOffset").is_some_and(|at| at > 0) {
                // Which lines these are isn't known.
                tool.file = None;
            }
        }
        ToolKind::Edit => {
            let replaced = str_at(&args, "Target").zip(str_at(&args, "Replacement"));
            tool.replaced
                .extend(replaced.map(|(old, new)| Replaced::new(old, new)));
        }
        ToolKind::Shell => {
            tool.command = str_at(&args, "CommandLine").map(str::to_owned);
            tool.background = args.get("IsDaemon").and_then(Value::as_bool) == Some(true);
        }
        _ => {}
    }
    Some(tool)
}

/// How a tool went, and the text the model got. Some results are encrypted: then there is none.
fn result(tool: &mut ToolCall, status: Option<i64>, payload: &Message, ask: &Message, ended: Time) {
    let result = payload.at(140).at(2);
    // Older versions have a message of its own for a command.
    let mut command = payload.at(28);
    let old = command.at(21).text(1).or(command.text(4));
    let text = result.text(1).or(old).or(ask.text(6)).unwrap_or_default();
    // What only a tool of this kind has, with the name of its message.
    let more = result.at(6);
    let (mut exit, mut late) = (command.number(6), command.flag(37));
    match more.text(1).and_then(|name| name.rsplit(['.', '/']).next()) {
        Some("RunCommand") => (exit, late) = (more.at(2).number(1), more.at(2).flag(2)),
        Some("Step") => {
            command = more.at(2).at(28);
            (exit, late) = (command.number(6), command.flag(37));
        }
        _ => {}
    }
    let failed = || {
        let said = text.strip_prefix("Command exited with code ");
        let said = || {
            said?
                .split(|c: char| c != '-' && !c.is_ascii_digit())
                .next()
        };
        let said = || said().is_some_and(|code| !matches!(code, "" | "0"));
        tool.kind == ToolKind::Shell && (late || exit.map_or_else(said, |code| code != 0))
    };
    let outcome = match status {
        Some(3) if failed() => Outcome::Failed,
        Some(3) => Outcome::Ok,
        Some(7) => Outcome::Failed,
        Some(6 | 12) => Outcome::Rejected,
        // It runs, or waits for the user.
        _ => return,
    };
    tool.answered(text, outcome, ended);
}
