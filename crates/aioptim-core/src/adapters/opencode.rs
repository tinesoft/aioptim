//! opencode (`opc`): the SQLite database `<XDG data>/opencode/opencode*.db`, or the JSON files in
//! `storage/` of the versions before 1.2. Kilo Code keeps the same store under other names.
//!
//! See `.scratch/aioptim/research/harness-store-opencode.md`. One database can hold two
//! generations of tables, and opencode never drops the old one. Both keep the same session ids,
//! so the older tables only add the sessions that the newer ones lack.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Row};
use serde_json::Value;

use super::common::{
    content_text, entries, first_line, open_db, str_at, u64_at, xdg_data, ParseErrors,
};
use super::{Adapter, AdapterWarning, ReadFile, StoreFile};
use crate::model::{
    estimate_tokens, AddOn, AddOnKind, Call, Event, HarnessId, LineRange, Outcome, Replaced,
    Session, SessionKey, ToolCall, ToolKind, Usage,
};
use crate::Env;

/// opencode, or a harness built from its code that keeps the same store under other names.
pub(crate) struct Engine {
    pub harness: HarnessId,
    /// Its folder in the XDG data folder.
    pub folder: &'static str,
    /// The variable that names another database.
    pub db_var: &'static str,
    /// How the names of its databases start: `opencode.db`, or `opencode-<channel>.db` for a
    /// preview release.
    pub db_names: &'static [&'static str],
}

pub(crate) static OPENCODE: Engine = Engine {
    harness: HarnessId::Opc,
    folder: "opencode",
    db_var: "OPENCODE_DB",
    db_names: &["opencode"],
};

impl Engine {
    /// `<XDG data home>/<folder>`, on every OS.
    fn data_root(&self, env: &Env) -> PathBuf {
        xdg_data(env).join(self.folder)
    }

    /// The database the variable names, relative to the data folder.
    fn named_db(&self, env: &Env) -> Option<PathBuf> {
        env.var(self.db_var)
            .filter(|v| *v != ":memory:")
            .map(|v| self.data_root(env).join(v))
            .filter(|p| p.is_file())
    }
}

fn is_json(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
}

impl Adapter for Engine {
    fn harness(&self) -> HarnessId {
        self.harness
    }

    fn stores(&self, env: &Env) -> Vec<PathBuf> {
        let root = self.data_root(env);
        let elsewhere = self.named_db(env).filter(|db| !db.starts_with(&root));
        [root].into_iter().chain(elsewhere).collect()
    }

    fn discover(&self, env: &Env) -> Vec<StoreFile> {
        let root = self.data_root(env);
        let mut dbs: Vec<PathBuf> = entries(&root)
            .into_iter()
            .filter(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                self.db_names.iter().any(|n| name.starts_with(n))
                    && name.ends_with(".db")
                    && p.is_file()
            })
            .collect();
        dbs.extend(self.named_db(env).filter(|db| !dbs.contains(db)));
        if !dbs.is_empty() {
            // The first run with a database copied the JSON files into it.
            return dbs.into_iter().map(StoreFile::sqlite).collect();
        }
        entries(&root.join("storage/session"))
            .iter()
            .flat_map(|project| entries(project))
            .filter(|p| is_json(p))
            .map(StoreFile::file)
            .collect()
    }

    fn read(&self, file: &StoreFile, from: &Path, only: Option<&HashSet<&str>>) -> ReadFile {
        if file.sqlite {
            read_db(self.harness, file, from, only)
        } else {
            read_json(self.harness, &file.path)
        }
    }
}

/// What every generation records about a session. Times are in milliseconds.
struct Head {
    id: String,
    parent: Option<String>,
    project: Option<String>,
    title: Option<String>,
    created: Option<i64>,
    updated: Option<i64>,
}

fn time(ms: Option<i64>) -> Option<DateTime<Utc>> {
    ms.and_then(DateTime::from_timestamp_millis)
}

/// A time in the object `v.time`.
fn time_at(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    time(v.get("time")?.get(key)?.as_i64())
}

fn read_db(
    harness: HarnessId,
    file: &StoreFile,
    from: &Path,
    only: Option<&HashSet<&str>>,
) -> ReadFile {
    let (tables, conn) = match open_db(from) {
        Ok(opened) => opened,
        Err(e) => return ReadFile::unreadable(&file.path, e.to_string()),
    };
    let has = |names: &[&str]| names.iter().all(|n| tables.contains(*n));
    let mut store = Store {
        harness,
        imports: imports(&conn),
        worktrees: worktrees(&conn),
        conn: &conn,
        only,
        parts: has(&["session_part"]),
        seen: HashSet::new(),
        errors: ParseErrors::default(),
        sessions: vec![],
    };
    let mut warnings = vec![];
    let mut unknown = |what: String| warnings.push(AdapterWarning::UnknownFormat { what });
    let v2 = has(&["session_v2", "session_message"]);
    let v1 = has(&["session", "message", "part"]);
    if !v1 && !v2 {
        unknown("no session tables".to_owned());
    }
    if v2 {
        if let Err(e) = store.read_v2() {
            unknown(format!("version 2 tables: {e}"));
        }
    }
    if v1 {
        if let Err(e) = store.read_v1() {
            unknown(format!("version 1 tables: {e}"));
        }
    }
    warnings.extend(store.errors.warning());
    ReadFile {
        sessions: store.sessions,
        warnings,
    }
}

/// Project id to its folder, for a session that names none.
fn worktrees(conn: &Connection) -> HashMap<String, String> {
    conn.prepare("SELECT id, worktree FROM project")
        .and_then(|mut s| {
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()
        })
        .unwrap_or_default()
}

/// Sessions Kilo Code made from a Claude Code or Codex one.
fn imports(conn: &Connection) -> HashSet<String> {
    conn.prepare("SELECT id FROM session WHERE json_extract(metadata, '$.migrate') IS NOT NULL")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default()
}

struct Store<'a> {
    harness: HarnessId,
    /// Sessions that started as a copy of another harness's.
    imports: HashSet<String>,
    conn: &'a Connection,
    only: Option<&'a HashSet<&'a str>>,
    worktrees: HashMap<String, String>,
    /// Version 2 keeps the parts of a message in a table of their own since October 2026.
    parts: bool,
    /// Sessions already read from the newer tables.
    seen: HashSet<String>,
    errors: ParseErrors,
    sessions: Vec<Session>,
}

impl Store<'_> {
    /// The sessions to read from `table`, a fork after the session it was copied from.
    fn heads(&mut self, table: &str) -> rusqlite::Result<Vec<Head>> {
        let mut query = self.conn.prepare(&format!(
            "SELECT id, parent_id, directory, project_id, title, time_created, time_updated
             FROM {table} ORDER BY time_created, id"
        ))?;
        let worktrees = &self.worktrees;
        let head = |r: &Row| {
            let folder: Option<String> = r.get(2)?;
            let project: Option<String> = r.get(3)?;
            Ok(Head {
                id: r.get(0)?,
                parent: r.get(1)?,
                project: folder
                    .filter(|f| !f.is_empty())
                    .or_else(|| worktrees.get(&project?).cloned()),
                title: r.get(4)?,
                created: r.get(5)?,
                updated: r.get(6)?,
            })
        };
        let mut heads: Vec<Head> = query
            .query_map([], head)?
            .collect::<rusqlite::Result<_>>()?;
        heads.retain(|h| {
            self.only.is_none_or(|ids| ids.contains(h.id.as_str())) && !self.seen.contains(&h.id)
        });
        Ok(heads)
    }

    fn json(&mut self, text: &str, id: &str) -> Option<Value> {
        serde_json::from_str(text)
            .map_err(|e| self.errors.add(|| format!("{id}: {e}")))
            .ok()
    }

    fn read_v2(&mut self) -> rusqlite::Result<()> {
        let conn = self.conn;
        let mut messages = conn.prepare(
            "SELECT id, type, time_created, data FROM session_message
             WHERE session_id = ?1 ORDER BY seq",
        )?;
        let mut parts = match self.parts {
            true => Some(conn.prepare(
                "SELECT data, type FROM session_part WHERE message_id = ?1 ORDER BY ordinal",
            )?),
            false => None,
        };
        for head in self.heads("session_v2")? {
            let mut t = Transcript::new(self.harness, &head);
            let mut rows = messages.query([&head.id])?;
            while let Some(row) = rows.next()? {
                let (id, kind): (String, String) = (row.get(0)?, row.get(1)?);
                if !matches!(kind.as_str(), "user" | "assistant" | "compaction") {
                    continue;
                }
                let created = time(row.get(2)?);
                let Some(data) = self.json(&row.get::<_, String>(3)?, &id) else {
                    continue;
                };
                match kind.as_str() {
                    "user" => t.prompt(str_at(&data, "text").unwrap_or_default(), created),
                    "compaction" => {
                        let model = data.get("model").and_then(|m| str_at(m, "id"));
                        t.call(model, &data, created, created);
                        if str_at(&data, "status") == Some("completed") {
                            t.events.push(Event::Compaction { ts: created });
                        }
                    }
                    _ => {
                        let mut all = vec![];
                        if let Some(parts) = &mut parts {
                            let mut rows = parts.query([&id])?;
                            while let Some(row) = rows.next()? {
                                if row.get::<_, String>(1)? == "tool" {
                                    all.extend(self.json(&row.get::<_, String>(0)?, &id));
                                }
                            }
                        }
                        let inline = data.get("content").and_then(Value::as_array);
                        all.extend(inline.into_iter().flatten().cloned());
                        let model = data.get("model").and_then(|m| str_at(m, "id"));
                        t.assistant(model, &data, &all, created);
                    }
                }
            }
            self.seen.insert(head.id.clone());
            self.sessions.extend(t.session(head));
        }
        Ok(())
    }

    fn read_v1(&mut self) -> rusqlite::Result<()> {
        let conn = self.conn;
        let mut messages = conn.prepare(
            "SELECT id, data FROM message WHERE session_id = ?1 ORDER BY time_created, id",
        )?;
        let mut parts = conn.prepare("SELECT data FROM part WHERE message_id = ?1 ORDER BY id")?;
        for head in self.heads("session")? {
            let mut t = Transcript::new(self.harness, &head);
            let mut rows = messages.query([&head.id])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let Some(message) = self.json(&row.get::<_, String>(1)?, &id) else {
                    continue;
                };
                let mut all = vec![];
                let mut rows = parts.query([&id])?;
                while let Some(row) = rows.next()? {
                    all.extend(self.json(&row.get::<_, String>(0)?, &id));
                }
                t.message_v1(&message, &all);
            }
            if self.imports.contains(&head.id) {
                t.drop_import();
            }
            self.sessions.extend(t.session(head));
        }
        Ok(())
    }
}

/// `storage/session/<project>/<id>.json`, its messages in `storage/message/<id>/`, and the parts
/// of each in `storage/part/<message>/`. The objects are those of the version 1 tables.
fn read_json(harness: HarnessId, path: &Path) -> ReadFile {
    let mut errors = ParseErrors::default();
    let mut load = |path: &Path| -> Option<Value> {
        serde_json::from_slice(&fs::read(path).ok()?)
            .map_err(|e| {
                errors.add(|| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    format!("{name}: {e}")
                })
            })
            .ok()
    };
    let mut out = ReadFile::default();
    let info = match fs::metadata(path) {
        Ok(_) => load(path),
        Err(e) => return ReadFile::unreadable(path, e.to_string()),
    };
    if let (Some(info), Some(storage)) = (info, path.ancestors().nth(3)) {
        let text = |key| str_at(&info, key).map(str::to_owned);
        let ms = |key| info.get("time")?.get(key)?.as_i64();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let head = Head {
            id: text("id").unwrap_or_else(|| stem.into_owned()),
            parent: text("parentID"),
            project: text("directory"),
            title: text("title"),
            created: ms("created"),
            updated: ms("updated"),
        };
        let folder = |kind: &str, id: &str| {
            let mut files = entries(&storage.join(kind).join(id));
            files.retain(|p| is_json(p));
            files
        };
        let mut messages: Vec<Value> = folder("message", &head.id)
            .iter()
            .filter_map(|p| load(p))
            .collect();
        messages.sort_by_key(|m| time_at(m, "created"));
        let mut t = Transcript::new(harness, &head);
        for message in &messages {
            let id = str_at(message, "id").unwrap_or_default();
            let parts: Vec<Value> = folder("part", id).iter().filter_map(|p| load(p)).collect();
            t.message_v1(message, &parts);
        }
        out.sessions.extend(t.session(head));
    }
    out.warnings.extend(errors.warning());
    out
}

struct Transcript {
    harness: HarnessId,
    /// Where the relative paths of its tools start.
    folder: PathBuf,
    events: Vec<Event>,
    first_prompt: Option<String>,
    subagent: bool,
    used: Vec<AddOn>,
    /// Size of the last text the model wrote.
    last_text: Option<u64>,
}

impl Transcript {
    fn new(harness: HarnessId, head: &Head) -> Self {
        Transcript {
            harness,
            folder: head.project.clone().unwrap_or_default().into(),
            events: vec![],
            first_prompt: None,
            subagent: head.parent.as_ref().is_some_and(|p| !p.is_empty()),
            used: vec![],
            last_text: None,
        }
    }

    fn session(self, head: Head) -> Option<Session> {
        let key = |id: String| SessionKey {
            harness: self.harness,
            id,
        };
        let last = self.events.iter().filter_map(Event::ts).max();
        let started = time(head.created).or(last)?;
        Some(Session {
            key: key(head.id),
            project: head.project.filter(|p| !p.is_empty()).map(PathBuf::from),
            title: head.title.filter(|t| !t.is_empty()).or(self.first_prompt),
            started,
            updated: time(head.updated).or(last)?.max(started),
            parent: head.parent.filter(|p| !p.is_empty()).map(key),
            subagent: None,
            returned_tokens: self.last_text.filter(|_| self.subagent),
            loaded: vec![],
            used: Some(self.used),
            events: self.events,
        })
    }

    /// Drops what was copied from another harness's session, which records no tokens here. That
    /// harness's own adapter reads the original.
    fn drop_import(&mut self) {
        let billed = |e: &Event| matches!(e, Event::Call(c) if c.usage.is_some());
        let own = self.events.iter().position(billed);
        let copied = &self.events[..own.unwrap_or(self.events.len())];
        // The first call of its own answers the last prompt before it.
        let asked = |e: &Event| matches!(e, Event::Prompt { .. });
        let prompt = own.and_then(|_| copied.iter().rposition(asked));
        let end = prompt.unwrap_or(copied.len());
        self.events.drain(..end);
    }

    fn prompt(&mut self, text: &str, ts: Option<DateTime<Utc>>) {
        self.first_prompt = self.first_prompt.take().or_else(|| first_line(text));
        self.events.push(Event::Prompt {
            ts,
            text: (!self.subagent && !text.is_empty()).then(|| text.to_owned()),
        });
    }

    fn message_v1(&mut self, message: &Value, parts: &[Value]) {
        let created = time_at(message, "created");
        if str_at(message, "role") == Some("user") {
            let hidden = |p: &Value| {
                ["synthetic", "ignored"]
                    .iter()
                    .any(|k| p.get(*k) == Some(&true.into()))
            };
            let mut written = parts
                .iter()
                .filter(|p| matches!(str_at(p, "type"), Some("text" | "file")) && !hidden(p));
            if let Some(first) = written.next() {
                self.prompt(str_at(first, "text").unwrap_or_default(), created);
            }
            return;
        }
        self.assistant(str_at(message, "modelID"), message, parts, created);
        // The answer to a request for a summary, which then replaces the context.
        if message.get("summary") == Some(&true.into()) && message.get("error").is_none() {
            self.events.push(Event::Compaction {
                ts: time_at(message, "completed").or(created),
            });
        }
    }

    /// One response, and the tools it asked for.
    fn assistant(
        &mut self,
        model: Option<&str>,
        data: &Value,
        parts: &[Value],
        created: Option<DateTime<Utc>>,
    ) {
        let error = data.get("error").filter(|e| !e.is_null());
        if error.is_some_and(is_limit) {
            self.events.push(Event::LimitReached {
                ts: time_at(data, "completed").or(created),
            });
        }
        for part in parts {
            if str_at(part, "type") == Some("text") {
                self.last_text = str_at(part, "text").map(estimate_tokens).or(self.last_text);
            }
        }
        let tools: Vec<ToolCall> = parts
            .iter()
            .filter(|p| str_at(p, "type").is_none_or(|t| t == "tool") && p.get("state").is_some())
            .map(|p| {
                used(p, &mut self.used);
                self.tool(p)
            })
            .collect();
        // The message is only complete when its tools are.
        let answered = time_at(data, "streamed")
            .or_else(|| tools.iter().filter_map(|t| t.started).min())
            .or_else(|| time_at(data, "completed"))
            .or(created);
        let used = self.call(model, data, created, answered);
        if !used && (error.is_none() || !tools.is_empty()) {
            self.events.push(Event::Call(Call {
                id: None,
                ts: answered,
                model: model.unwrap_or_default().to_owned(),
                usage: None,
            }));
        }
        self.events.extend(tools.into_iter().map(Event::Tool));
    }

    /// Adds the call `data` was billed for; `false` when it records no tokens.
    fn call(
        &mut self,
        model: Option<&str>,
        data: &Value,
        created: Option<DateTime<Utc>>,
        ts: Option<DateTime<Utc>>,
    ) -> bool {
        let Some(tokens) = data.get("tokens") else {
            return false;
        };
        let cache = tokens.get("cache").unwrap_or(&Value::Null);
        let usage = Usage {
            input: count(tokens, "input"),
            // Billed as output, and counted apart.
            output: count(tokens, "output") + count(tokens, "reasoning"),
            cache_read: count(cache, "read"),
            cache_write: count(cache, "write"),
            cache_write_1h: 0,
        };
        if usage == Usage::default() {
            return false;
        }
        // A fork gives the messages it copies new ids, but keeps their time and tokens.
        let id = created.map(|c| {
            format!(
                "{} {} {} {} {} {}",
                self.harness.code(),
                c.timestamp_millis(),
                usage.input,
                usage.output,
                usage.cache_read,
                usage.cache_write
            )
        });
        self.events.push(Event::Call(Call {
            id,
            ts,
            model: model.unwrap_or_default().to_owned(),
            usage: Some(usage),
        }));
        true
    }

    fn tool(&self, part: &Value) -> ToolCall {
        let name = str_at(part, "name").or_else(|| str_at(part, "tool"));
        let name = name.unwrap_or("tool");
        let state = part.get("state").unwrap_or(&Value::Null);
        let input = state.get("input").unwrap_or(&Value::Null);
        let meta = state.get("metadata").unwrap_or(&Value::Null);
        let mut tool = ToolCall::new(name, kind(name));
        let output = match state.get("output") {
            Some(output) => content_text(Some(output)),
            None => content_text(state.get("content")),
        };
        let error = state.get("error");
        let message = error.and_then(|e| e.as_str().or_else(|| str_at(e, "message")));

        // Version 1 times the state, version 2 the part, where `ran` leaves out any wait.
        tool.started = time_at(state, "start")
            .or_else(|| time_at(part, "ran"))
            .or_else(|| time_at(part, "created"));
        tool.ended = time_at(state, "end").or_else(|| time_at(part, "completed"));
        if let (Some(asked), Some(ran)) = (time_at(part, "created"), time_at(part, "ran")) {
            tool.waited_ms = Some((ran - asked).num_milliseconds().max(0) as u64);
        }
        tool.pruned = time_at(state, "compacted");
        if let (Some(old), Some(new)) = (str_at(input, "oldString"), str_at(input, "newString")) {
            tool.replaced = vec![Replaced::new(old, new)];
        }
        let file = ["path", "filePath"].iter().find_map(|k| str_at(input, k));
        if matches!(tool.kind, ToolKind::Read | ToolKind::Edit) {
            tool.file = file.map(|f| self.folder.join(f));
        }
        if tool.kind == ToolKind::Shell {
            tool.command = str_at(input, "command").map(str::to_owned);
        }
        tool.background = input.get("background") == Some(&true.into())
            || meta.get("background") == Some(&true.into())
            || str_at(meta, "status") == Some("running");
        tool.output_tokens = estimate_tokens(if output.is_empty() {
            message.unwrap_or_default()
        } else {
            &output
        });

        tool.found_nothing = tool.kind == ToolKind::Search && output.starts_with("No files found");
        tool.outcome = match str_at(state, "status") {
            Some("completed") => match meta.get("exit").and_then(Value::as_i64) {
                Some(code) if code != 0 => Outcome::Failed,
                None if tool.kind == ToolKind::Shell => stopped(meta, &output),
                _ => Outcome::Ok,
            },
            Some("error") if is_refusal(error, message) => Outcome::Rejected,
            Some("error") => Outcome::Failed,
            _ => Outcome::Unknown,
        };
        if tool.outcome == Outcome::Failed {
            tool.error = Some(message.map_or_else(|| output.clone(), str::to_owned));
        }
        if tool.outcome == Outcome::Ok {
            tool.changed = self.changed(meta);
            if tool.kind == ToolKind::Edit && tool.file.is_none() {
                tool.file = tool.changed.first().cloned();
            }
        }
        if tool.kind == ToolKind::Read {
            tool.range = range(input, meta, &output);
            tool.total_lines = meta.pointer("/display/totalLines").and_then(Value::as_u64);
        }
        tool
    }

    /// The files an edit, or a script, changed.
    fn changed(&self, meta: &Value) -> Vec<PathBuf> {
        meta.get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| ["file", "filePath"].iter().find_map(|k| str_at(f, k)))
            .map(|f| self.folder.join(f))
            .collect()
    }
}

/// The add-on a tool call uses.
fn used(part: &Value, out: &mut Vec<AddOn>) {
    let name = str_at(part, "name").or_else(|| str_at(part, "tool"));
    let name = name.unwrap_or_default();
    let input = part.pointer("/state/input").unwrap_or(&Value::Null);
    match name {
        "skill" => out.extend(str_at(input, "name").map(|n| AddOn::new(AddOnKind::Skill, n))),
        "task" | "subagent" => {
            let started = str_at(input, "subagent_type");
            out.extend(started.map(|n| AddOn::new(AddOnKind::Subagent, n)));
        }
        // An MCP tool is `server_tool`, and both may hold more `_`. Every start may be the
        // server: a server must not look unused when it isn't.
        _ => out.extend(
            name.match_indices('_')
                .map(|(at, _)| AddOn::new(AddOnKind::Mcp, &name[..at])),
        ),
    }
}

/// A count of tokens, which JavaScript may have written as `12.0`.
fn count(v: &Value, key: &str) -> u64 {
    match v.get(key).and_then(Value::as_f64) {
        Some(n) if n.fract() != 0.0 => n.max(0.0) as u64,
        _ => u64_at(v, key),
    }
}

fn kind(name: &str) -> ToolKind {
    match name {
        "read" => ToolKind::Read,
        "grep" | "glob" | "list" | "semantic_search" => ToolKind::Search,
        "edit" | "write" | "patch" | "multiedit" | "apply_patch" => ToolKind::Edit,
        "shell" | "bash" => ToolKind::Shell,
        "subagent" | "task" => ToolKind::Subagent,
        // opencode doesn't record which tools come from an MCP server.
        _ => ToolKind::Other,
    }
}

/// A command that ended without an exit code.
fn stopped(meta: &Value, output: &str) -> Outcome {
    if meta.get("timeout").is_some()
        || output.contains("terminated command after exceeding timeout")
    {
        Outcome::Failed
    } else if meta.get("killed").is_some() || output.contains("User aborted the command") {
        Outcome::Rejected
    } else {
        Outcome::Unknown
    }
}

fn is_refusal(error: Option<&Value>, message: Option<&str>) -> bool {
    let kind = error.and_then(|e| str_at(e, "type"));
    matches!(
        kind,
        Some("permission.rejected" | "aborted" | "tool.interrupted")
    ) || message.is_some_and(|m| {
        m.contains("rejected permission")
            || m.contains("specified a rule which prevents")
            || m.contains("Tool execution aborted")
    })
}

/// The provider refused the call because a usage limit was reached.
fn is_limit(error: &Value) -> bool {
    matches!(
        str_at(error, "type"),
        Some("provider.quota" | "provider.rate-limit" | "provider.free-limit")
    ) || error.pointer("/data/statusCode").and_then(Value::as_u64) == Some(429)
}

/// The lines a read showed. It stops at opencode's own limit, and then says where to go on.
fn range(input: &Value, meta: &Value, output: &str) -> LineRange {
    let shown = meta.get("display").filter(|d| d.get("lineStart").is_some());
    if let Some(d) = shown {
        let (from, to) = (u64_at(d, "lineStart"), u64_at(d, "lineEnd"));
        return if from <= 1 && to >= u64_at(d, "totalLines") {
            LineRange::Whole
        } else {
            LineRange::Lines(from, to)
        };
    }
    let number = |key: &str| input.get(key).and_then(Value::as_u64).filter(|n| *n > 0);
    let from = number("offset").unwrap_or(1);
    let cut = meta.get("truncated") == Some(&true.into());
    let next = || {
        let number = |after: &str| {
            let digits = after.split(|c: char| !c.is_ascii_digit()).next()?;
            digits.parse::<u64>().ok()
        };
        match output.rsplit_once("offset: ") {
            Some((_, next)) => number(next),
            None => number(output.rsplit_once("beyond line ")?.1).map(|last| last + 1),
        }
    };
    match (cut.then(next).flatten(), number("limit")) {
        (Some(next), _) if next > from => LineRange::Lines(from, next - 1),
        (_, Some(limit)) => LineRange::Lines(from, from.saturating_add(limit - 1)),
        _ if from > 1 => LineRange::Lines(from, u64::MAX),
        // Cut, without saying where: all that is known is the start.
        _ if cut => LineRange::Lines(1, 1),
        _ => LineRange::Whole,
    }
}
