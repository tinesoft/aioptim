//! The rules that read the setup: agent files, add-ons, hooks and CI jobs. The sessions say how
//! often each part of it was loaded, and which parts were used.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::describe::{by_hand, written, PLACES, WORKING};
use super::total::Claim;
use super::{evidence, main_model, roots, weigh, Finding, Said, Scope, Seen, EVIDENCE};
use crate::db::finding_hash;
use crate::facts::Fact;
use crate::fix::{Change, Fix, FixKind};
use crate::model::{estimate_tokens, AddOnKind, HarnessId};
use crate::rules::{RuleId, Waste};
use crate::setup::addons::{self, Installed};
use crate::setup::checks::{self, Added};
use crate::setup::text::{self, Section};
use crate::setup::{self, guardrails, FileIndex};
use crate::Result;

/// Sessions it takes to call something unused.
const MIN_UNUSED: usize = 10;
/// Always-loaded files may hold this many tokens.
const MAX_LOADED: u64 = 2_000;
/// A shorter section isn't worth a file of its own.
const MIN_SECTION: u64 = 150;
/// A section can be judged when it names this many files or commands.
const MIN_NAMES: usize = 2;
/// Lines two files must share.
const MIN_SHARED: usize = 3;

/// The subject of `Scope::repeated_reads`.
pub(super) const REPEATED_READS: &str = "repeated reads";

/// The tokens that a subagent session read again, when it read enough files that its parent read
/// too.
pub(super) fn reads_again(repeated: &HashMap<i64, (u64, u64)>, session: i64) -> Option<u64> {
    /// Files both must have read whole.
    const MIN_FILES: u64 = 3;
    let (files, tokens) = repeated.get(&session)?;
    (*files >= MIN_FILES).then_some(*tokens)
}

pub(super) struct SetupFinding {
    pub finding: Finding,
    /// Folders whose long searches this finding explains.
    pub explains: Vec<String>,
}

impl SetupFinding {
    /// It is about these lines of a file, by their number.
    fn lines<'l>(mut self, file: &str, lines: impl Iterator<Item = (usize, &'l String)>) -> Self {
        let claim = lines.map(|(n, line)| (file.to_owned(), n, estimate_tokens(line) + 1));
        self.finding.claim.lines = claim.collect();
        self
    }
}

/// An agent file, and the harnesses that load it.
struct AgentFile {
    path: PathBuf,
    /// As shown and as edits name it.
    name: String,
    text: String,
    harnesses: Vec<HarnessId>,
}

impl<'a> Scope<'a> {
    pub(super) fn setup_findings(&self) -> Result<Vec<SetupFinding>> {
        let mut out = vec![];
        if !self.global && self.root.is_none() {
            return Ok(out);
        }
        let files = self.agent_files();
        let mut index = FileIndex::default();
        out.extend(self.unused_servers()?);
        out.extend(self.unused_skills()?);
        out.extend(self.sprawl(&files)?);
        out.extend(self.duplicates(&files));
        out.extend(files.iter().filter_map(|f| self.bare_prohibition(f)));
        if let Some(root) = self.root {
            let rails = guardrails::read(root);
            for file in &files {
                out.extend(self.stale_lines(root, file, &mut index));
                out.extend(self.cached_lookup(root, file, &rails));
            }
            out.extend(self.unread_pointers(root, &files)?);
            out.extend(self.no_guardrail(root, &rails));
            out.extend(self.broken_guardrail(root, &rails, &mut index));
        }
        Ok(out)
    }

    /// The files every session of this scope loads. Those of the user are the global section's.
    fn agent_files(&self) -> Vec<AgentFile> {
        let mut files: BTreeMap<PathBuf, Vec<HarnessId>> = BTreeMap::new();
        for harness in super::harnesses(self.rows.iter().copied()) {
            let loaded = match self.root {
                Some(root) => setup::loaded_files(root, harness),
                None => setup::user_files(&self.setting.core.env, harness),
            };
            for file in loaded {
                files.entry(file).or_default().push(harness);
            }
        }
        files
            .into_iter()
            .filter_map(|(path, harnesses)| {
                Some(AgentFile {
                    text: fs::read_to_string(&path).ok()?,
                    name: self.name(&path),
                    path,
                    harnesses,
                })
            })
            .collect()
    }

    /// `path` as an edit names it: relative to the project, else absolute.
    fn name(&self, path: &Path) -> String {
        let inside = self.root.and_then(|r| path.strip_prefix(r).ok());
        inside.unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    /// `path` as it is shown.
    fn shown(&self, name: &str) -> String {
        self.setting.core.env.tilde(Path::new(name))
    }

    /// The sessions of these harnesses, each with what `tokens` in an always-loaded file cost it.
    /// `None` when nobody can say.
    fn loading(&self, harnesses: &[HarnessId], tokens: impl Into<Option<u64>>) -> Vec<Seen<'a>> {
        let tokens = tokens.into();
        self.rows
            .iter()
            .filter(|r| harnesses.contains(&r.harness))
            .map(|row| self.seen(row, tokens.and_then(|t| self.loaded(row, t)), 0))
            .collect()
    }

    /// `None` when too few sessions show it.
    fn setup_finding(
        &self,
        rule: RuleId,
        subject: &str,
        said: Said,
        mut seen: Vec<Seen>,
        label: &str,
    ) -> Option<SetupFinding> {
        if roots(&seen) < self.min_sessions {
            return None;
        }
        super::costliest_first(&mut seen);
        let shown = seen
            .iter()
            .filter(|s| s.row.session == s.row.root)
            .take(EVIDENCE)
            .map(|s| evidence(s.row, None, label.to_owned()))
            .collect();
        let mut finding = self.finding(rule, subject, said, &seen, shown);
        finding.claim.loaded = seen.iter().map(|s| (s.row.id, s.weighted)).collect();
        Some(SetupFinding {
            finding,
            explains: vec![],
        })
    }

    // ── add-ons ──────────────────────────────────────────────────────────────

    /// The sessions that could have used an add-on, when there are enough and none did. The
    /// second value is false when nothing records that it was loaded.
    fn idle(&self, a: &Installed, harness: HarnessId) -> Result<Option<(Vec<Seen<'a>>, bool)>> {
        let of = |fact| self.holders(fact);
        if !of(Fact::Used(&a.add_on))?.is_empty() {
            return Ok(None);
        }
        let mut could: HashSet<_> = of(Fact::RecordsUse)?;
        could.retain(|(h, _)| *h == harness);
        let known = !of(Fact::RecordsLoaded(a.add_on.kind))?.is_empty();
        if known {
            let loaded = of(Fact::Loaded(&a.add_on))?;
            could.retain(|root| loaded.contains(root));
        }
        if could.len() < MIN_UNUSED {
            return Ok(None);
        }
        let seen = self
            .rows
            .iter()
            .filter(|r| could.contains(&(r.harness, r.root.as_str())))
            // A subagent may load less than its parent does.
            .filter(|r| r.session == r.root)
            .map(|row| self.seen(row, self.loaded(row, a.tokens.unwrap_or(0)), 0))
            .collect();
        Ok(Some((seen, known)))
    }

    fn unused_servers(&self) -> Result<Vec<SetupFinding>> {
        let mut out = vec![];
        for harness in super::harnesses(self.rows.iter().copied()) {
            let mut names = vec![];
            let mut seen: Vec<Seen> = vec![];
            let mut known = true;
            let mut fix = Fix::new(
                FixKind::Config,
                "Remove it here. Add it back in the project that needs it.",
            );
            for server in addons::servers(&self.setting.core.env, self.root, harness) {
                let Some((idle, recorded)) = self.idle(&server, harness)? else {
                    continue;
                };
                known &= recorded;
                merge(&mut seen, idle);
                fix = fix.edit(
                    self.name(&server.file),
                    Change::RemoveKey { path: server.key },
                );
                names.push(server.name);
            }
            let Some(first) = names.first() else { continue };
            fix.target = fix.target.map(|t| self.shown(&t));
            let title = match names.len() {
                1 => format!("Turn off the {first} MCP server"),
                n => format!("Turn off {n} MCP servers nobody calls"),
            };
            let sessions = roots(&seen);
            let said = Said {
                title,
                why: format!(
                    "Not called in {sessions} sessions: {}. What it costs isn't recorded.",
                    names.join(", ")
                ),
                possible: (!known).then_some(
                    "The sessions don't record which servers were loaded, so it may be new.",
                ),
                fix,
            };
            let subject = format!("{} servers", harness.code());
            let found = self.setup_finding(RuleId::UnusedMcp, &subject, said, seen, "0 calls");
            out.extend(found.map(|mut f| {
                // The harness may load a server's tools only when they are needed.
                f.finding.saving.tokens = None;
                f.finding.saving.usd = None;
                f.finding.saving.token_share = None;
                f
            }));
        }
        Ok(out)
    }

    fn unused_skills(&self) -> Result<Option<SetupFinding>> {
        let harness = HarnessId::Cla;
        if !self.rows.iter().any(|r| r.harness == harness) {
            return Ok(None);
        }
        let dir = match self.root {
            Some(root) => root.join(".claude"),
            None => addons::claude_dir(&self.setting.core.env),
        };
        let mut names = vec![];
        let mut subagents = vec![];
        let mut seen: Vec<Seen> = vec![];
        let mut known = true;
        let mut tokens = 0;
        let mut fix = Fix::new(FixKind::Config, "");
        for skill in addons::skills(&dir) {
            let Some((idle, recorded)) = self.idle(&skill, harness)? else {
                continue;
            };
            known &= recorded;
            merge(&mut seen, idle);
            tokens += skill.tokens.unwrap_or(0);
            if skill.add_on.kind == AddOnKind::Subagent {
                subagents.push(skill.name.clone());
            } else {
                fix = fix.edit(
                    self.name(&skill.file),
                    Change::SetFrontMatter {
                        key: "disable-model-invocation".to_owned(),
                        value: "true".to_owned(),
                    },
                );
            }
            names.push(skill.name);
        }
        let Some(first) = names.first() else {
            return Ok(None);
        };
        if names.len() > subagents.len() {
            fix.text =
                "Load it only when you type its name. Its description stops loading.".to_owned();
        }
        if !subagents.is_empty() {
            let remove = format!(
                " Remove the subagents nobody starts: {}.",
                subagents.join(", ")
            );
            fix.text = format!("{}{remove}", fix.text).trim().to_owned();
        }
        fix.target = Some(match names.len() {
            1 => fix.target.map_or_else(
                || self.shown(&self.name(&dir.join("agents"))),
                |t| self.shown(&t),
            ),
            _ => self.shown(&self.name(&dir)),
        });
        let title = match (names.len(), subagents.len()) {
            (1, 0) => format!("Make the {first} skill manual only"),
            (1, _) => format!("Remove the {first} subagent"),
            (n, 0) => format!("Make {n} unused skills manual only"),
            (n, _) => format!("Stop loading {n} skills and subagents nobody uses"),
        };
        let said = Said {
            title,
            why: format!(
                "Described to the model in {} sessions, and never used: {}.",
                roots(&seen),
                names.join(", ")
            ),
            possible: (!known)
                .then_some("The sessions don't record which skills were loaded, so it may be new."),
            fix: fix.loads(-(tokens as i64)),
        };
        Ok(self.setup_finding(RuleId::UnusedSkill, "skills", said, seen, "not used"))
    }

    // ── agent files ──────────────────────────────────────────────────────────

    fn sprawl(&self, files: &[AgentFile]) -> Result<Vec<SetupFinding>> {
        let mut out = vec![];
        let total = |harness| -> u64 {
            files
                .iter()
                .filter(|f| f.harnesses.contains(&harness))
                .map(|f| estimate_tokens(&f.text))
                .sum()
        };
        let long = |f: &AgentFile| f.harnesses.iter().any(|h| total(*h) > MAX_LOADED);
        let mut worked = None;
        for file in files.iter().filter(|f| long(f)) {
            let sessions = match &worked {
                Some(w) => w,
                None => worked.insert(self.holders(Fact::Worked)?),
            };
            let sessions: HashSet<_> = sessions
                .iter()
                .filter(|(h, _)| file.harnesses.contains(h))
                .copied()
                .collect();
            if sessions.len() < MIN_UNUSED {
                continue;
            }
            for section in text::sections(&file.text) {
                let names = section.paths.len() + section.commands.len();
                if section.tokens() < MIN_SECTION || names < MIN_NAMES {
                    continue;
                }
                let mut used = HashSet::new();
                for path in &section.paths {
                    used.extend(self.holders(Fact::Touched(path))?);
                }
                for command in &section.commands {
                    used.extend(self.holders(Fact::Ran(command))?);
                }
                let used = used.intersection(&sessions).count();
                if used * 10 <= sessions.len() {
                    out.extend(self.sprawl_finding(file, &section, used, sessions.len()));
                }
            }
        }
        Ok(out)
    }

    fn sprawl_finding(
        &self,
        file: &AgentFile,
        section: &Section,
        used: usize,
        of: usize,
    ) -> Option<SetupFinding> {
        let folder = file.path.parent()?;
        let doc = format!("docs/{}.md", section.slug());
        let pointer = format!("Before work on this, read `{doc}`.");
        let new = vec![section.lines[0].clone(), String::new(), pointer.clone()];
        let left: u64 = new.iter().map(|l| estimate_tokens(l) + 1).sum();
        let saved = section.tokens().checked_sub(left).filter(|s| *s > 0)?;
        let mut fix = Fix::new(
            FixKind::Pointer,
            format!("Move it to `{doc}`, and leave a line that says when to read it."),
        )
        .target(self.shown(&file.name))
        .loads(-(saved as i64));
        if !section.slug().is_empty() && !folder.join(&doc).exists() {
            fix = fix
                .edit(
                    file.name.clone(),
                    Change::ReplaceLines {
                        first: section.first,
                        old: section.lines.clone(),
                        new,
                    },
                )
                .edit(
                    self.name(&folder.join(&doc)),
                    Change::CreateFile {
                        text: format!("# {}\n{}\n", section.heading, section.lines[1..].join("\n")),
                    },
                );
        }
        let name = self.shown(&file.name);
        let said = Said {
            title: format!("Move “{}” out of {name}", section.heading),
            why: format!(
                "{} lines load in every session. {used} of {of} sessions touched a file or ran a \
                 command they name.",
                section.lines.len()
            ),
            possible: Some("An agent can follow a section without touching what it names."),
            fix,
        };
        let subject = format!("{} {}", file.name, section.heading);
        let seen = self.loading(&file.harnesses, saved);
        let found = self.setup_finding(RuleId::Sprawl, &subject, said, seen, "loaded")?;
        Some(found.lines(&file.name, (section.first..).zip(&section.lines)))
    }

    fn duplicates(&self, files: &[AgentFile]) -> Vec<SetupFinding> {
        let mut out = vec![];
        for (n, a) in files.iter().enumerate() {
            for b in &files[n + 1..] {
                let both: Vec<HarnessId> = a
                    .harnesses
                    .iter()
                    .filter(|h| b.harnesses.contains(h))
                    .copied()
                    .collect();
                // AGENTS.md is the single source, else the file that is loaded first.
                let (keep, cut) = if b.name.ends_with("AGENTS.md") {
                    (b, a)
                } else {
                    (a, b)
                };
                let lines = text::shared(&keep.text, &cut.text);
                if both.is_empty() || lines.len() < MIN_SHARED {
                    continue;
                }
                let tokens: u64 = lines.iter().map(|(_, l)| estimate_tokens(l) + 1).sum();
                let (kept, from) = (self.shown(&keep.name), self.shown(&cut.name));
                let fix = Fix::new(
                    FixKind::Pointer,
                    format!("{kept} becomes the single source. Remove the lines from {from}."),
                )
                .target(from.clone());
                let said = Said {
                    title: format!("Keep one copy of the lines in {kept} and {from}"),
                    why: format!(
                        "{} lines are the same in both, and both are loaded in every session.",
                        lines.len()
                    ),
                    possible: None,
                    fix: remove(fix, &cut.name, &lines).loads(-(tokens as i64)),
                };
                let subject = format!("{} {}", keep.name, cut.name);
                let seen = self.loading(&both, tokens);
                let found =
                    self.setup_finding(RuleId::Duplicate, &subject, said, seen, "loaded twice");
                let lines = lines.iter().map(|(n, line)| (*n, line));
                out.extend(found.map(|f| f.lines(&cut.name, lines)));
            }
        }
        out
    }

    fn cached_lookup(
        &self,
        root: &Path,
        file: &AgentFile,
        rails: &guardrails::Guardrails,
    ) -> Option<SetupFinding> {
        let lines = text::lookups(root, &file.text, rails);
        let tokens: u64 = lines.iter().map(|(_, l)| estimate_tokens(l) + 1).sum();
        if lines.is_empty() {
            return None;
        }
        let fix = Fix::new(
            FixKind::Rule,
            "Remove the lines: the agent can look this up, and a copy goes out of date.",
        );
        let said = Said {
            title: format!(
                "Cut {} lines the repo already says from {}",
                lines.len(),
                file.name
            ),
            why: "They repeat the project's scripts or its folders, in every session.".to_owned(),
            possible: Some("A line may point out something the scripts or folders don't show."),
            fix: remove(fix, &file.name, &lines).loads(-(tokens as i64)),
        };
        let seen = self.loading(&file.harnesses, tokens);
        let found = self.setup_finding(RuleId::CachedLookup, &file.name, said, seen, "loaded")?;
        Some(found.lines(&file.name, lines.iter().map(|(n, line)| (*n, line))))
    }

    fn stale_lines(
        &self,
        root: &Path,
        file: &AgentFile,
        index: &mut FileIndex,
    ) -> Option<SetupFinding> {
        let name = &file.name;
        let lines = setup::stale_lines(root, &file.path, index);
        if lines.is_empty() {
            return None;
        }
        let count: usize = lines.iter().map(|l| l.paths.len()).sum();
        let (paths, exist) = if count == 1 {
            ("path", "does")
        } else {
            ("paths", "do")
        };
        let mut change: i64 = 0;
        let mut unresolved = vec![];
        let mut fix = Fix::new(FixKind::Rule, "").target(name.clone());
        for l in &lines {
            match &l.corrected {
                Some(new) => {
                    change += estimate_tokens(new) as i64 - l.tokens() as i64;
                    fix = fix.edit(
                        name.clone(),
                        Change::ReplaceLines {
                            first: l.number,
                            old: vec![l.text.clone()],
                            new: vec![new.clone()],
                        },
                    );
                }
                None => unresolved.push(format!("line {} ({})", l.number, l.paths.join(", "))),
            }
        }
        fix.text = match (fix.edits.is_empty(), unresolved.is_empty()) {
            (_, true) => "Point to where the files are now.".to_owned(),
            (true, false) => format!("Correct or remove {}.", unresolved.join("; ")),
            (false, false) => format!(
                "Point to where the files are now. Then correct or remove {}.",
                unresolved.join("; ")
            ),
        };
        let said = Said {
            title: format!("Fix {count} {paths} in {name} that {exist} not exist"),
            why: "Agents are sent to files that are not there, in every session that loads this \
                  file."
                .to_owned(),
            possible: None,
            fix: fix.loads(change),
        };
        let tokens: u64 = lines.iter().map(setup::StaleLine::tokens).sum();
        let seen = self.loading(&file.harnesses, tokens);
        let found = self.setup_finding(RuleId::StaleLine, name, said, seen, "loaded")?;
        Some(found.lines(name, lines.iter().map(|l| (l.number, &l.text))))
    }

    fn bare_prohibition(&self, file: &AgentFile) -> Option<SetupFinding> {
        let lines = text::bare_prohibitions(&file.text);
        let list: Vec<String> = lines
            .iter()
            .take(5)
            .map(|(n, l)| {
                let line = super::clip(&crate::redact::redact(l), super::MAX_TITLE);
                format!("line {n} (“{line}”)")
            })
            .collect();
        let name = self.shown(&file.name);
        let title = match lines.len() {
            0 => return None,
            1 => format!("Say what to do instead, in {name}"),
            n => format!("Say what to do instead, in {n} lines of {name}"),
        };
        let more = match lines.len() - list.len() {
            0 => String::new(),
            n => format!("; and {n} more"),
        };
        let said = Said {
            title,
            why: "They only say what not to do, so the agent has to guess what you want."
                .to_owned(),
            possible: Some("Only the wording is checked; what to do may be clear from the rest."),
            fix: Fix::new(
                FixKind::Rule,
                format!(
                    "Add the behaviour you want beside {}{more}.",
                    list.join("; ")
                ),
            )
            .target(name.clone()),
        };
        let seen = self.loading(&file.harnesses, None);
        self.setup_finding(RuleId::BareProhibition, &file.name, said, seen, "loaded")
    }

    /// A doc that names the folder where long searches end, in sessions that never opened it.
    fn unread_pointers(&self, root: &Path, files: &[AgentFile]) -> Result<Vec<SetupFinding>> {
        let searched: HashSet<i64> = self
            .rows
            .iter()
            .flat_map(|r| &r.hits)
            .filter(|h| h.rule == RuleId::LongSearch)
            .map(|h| h.subject)
            .collect();
        let mut out = vec![];
        if searched.is_empty() {
            return Ok(out);
        }
        let mut docs: BTreeMap<String, &AgentFile> = BTreeMap::new();
        for file in files {
            for section in setup::named_paths(&file.text) {
                let loaded = files.iter().any(|f| f.name == section);
                if section.ends_with(".md") && !loaded && root.join(&section).is_file() {
                    docs.entry(section).or_insert(file);
                }
            }
        }
        let folder_hash = |folder: &str| finding_hash(self.path, RuleId::LongSearch, folder);
        for (doc, file) in docs {
            let text = fs::read_to_string(root.join(&doc)).unwrap_or_default();
            let mut folders = BTreeSet::new();
            for path in setup::named_paths(&text) {
                folders.extend(path.rsplit_once('/').map(|(folder, _)| folder.to_owned()));
                folders.insert(path);
            }
            folders.retain(|f| searched.contains(&folder_hash(f)));
            if folders.is_empty() {
                continue;
            }
            let opened = self.holders(Fact::Touched(&doc))?;
            let hashes: HashSet<i64> = folders.iter().map(|f| folder_hash(f)).collect();
            let (mut seen, mut hits) = (vec![], vec![]);
            for row in self.rows {
                if opened.contains(&(row.harness, row.root.as_str())) {
                    continue;
                }
                let weights = self.setting.core.prices.weights(main_model(row));
                for hit in &row.hits {
                    if hit.rule == RuleId::LongSearch && hashes.contains(&hit.subject) {
                        seen.push(self.seen(row, weigh(&hit.waste, &weights), hit.ms));
                        hits.push((row.id, hit.subject));
                    }
                }
            }
            if roots(&seen) < 2 {
                continue;
            }
            let list: Vec<String> = folders.iter().map(|f| format!("`{f}/`")).collect();
            let line = format!("Before you search for {}, read `{doc}`.", list.join(" or "));
            let said = Said {
                title: format!("Say when to read {doc}"),
                why: format!(
                    "It names {}, where these sessions ended after 15 or more searches. None of \
                     them opened it.",
                    list.join(" and ")
                ),
                possible: Some("The doc names the folder, but may not hold what was searched for."),
                fix: Fix::new(
                    FixKind::Pointer,
                    "Say what the doc answers, and when to read it.",
                )
                .line(Some(&file.name), PLACES, line),
            };
            let found = self.setup_finding(RuleId::UnreadPointer, &doc, said, seen, "not opened");
            out.extend(found.map(|mut f| {
                f.finding.claim = Claim {
                    hits,
                    ..Claim::default()
                };
                f.explains = folders.into_iter().collect();
                f
            }));
        }
        Ok(out)
    }

    // ── guardrails ───────────────────────────────────────────────────────────

    fn no_guardrail(&self, root: &Path, rails: &guardrails::Guardrails) -> Option<SetupFinding> {
        // In a folder inside a repository, the hooks and CI jobs are higher up.
        let missing = rails.unguarded();
        if missing.is_empty() || !root.join(".git").exists() {
            return None;
        }
        let run = |quick: bool| -> Vec<String> {
            missing
                .iter()
                .filter(|(_, q)| *q == quick)
                .map(|(name, _)| rails.scripts[name].run.clone())
                .collect()
        };
        let (quick, slow) = (run(true), run(false));
        let names: Vec<String> = missing.iter().map(|(n, _)| format!("`{n}`")).collect();
        let and = |list: &[String]| list.join("` and `");
        // Slow checks go to CI. Quick ones too, when there is no hook to put them in.
        let hook = Some(&quick)
            .filter(|q| !q.is_empty())
            .and_then(|q| checks::on_commit(root, rails, q));
        let left = if hook.is_some() {
            slow.clone()
        } else {
            [quick.clone(), slow.clone()].concat()
        };
        let ci = Some(&left)
            .filter(|l| !l.is_empty())
            .and_then(|l| checks::in_ci(root, rails, l));
        let on_commit = !quick.is_empty() && (hook.is_some() || ci.is_none());
        let fix = match (hook, ci) {
            (Some(hook), Some(ci)) => {
                let text = "Run the quick scripts on every commit, and the slow ones in CI.";
                let note = hook.note.or(ci.note);
                let edits = [hook.edits, ci.edits].concat();
                written(text, Added { edits, note })
            }
            (None, Some(ci)) => written(
                "Run the scripts that already exist in the CI job that is there.",
                ci,
            ),
            (None, None) if quick.is_empty() => Fix::new(
                FixKind::Check,
                format!("Add a CI job that runs `{}`.", and(&slow)),
            ),
            (hook, None) => {
                let mut text = "Run the scripts that already exist on every commit.".to_owned();
                if !slow.is_empty() {
                    text.push_str(&format!(" Leave `{}` to a CI job.", and(&slow)));
                }
                match hook {
                    Some(hook) => written(&text, hook),
                    None => Fix::new(FixKind::Check, format!("{text} {}", by_hand(&quick))),
                }
            }
        };
        let said = Said {
            title: match (on_commit, quick.is_empty()) {
                (true, _) => {
                    let quick = missing.iter().filter(|(_, q)| *q);
                    let quick: Vec<String> = quick.map(|(n, _)| format!("`{n}`")).collect();
                    format!("Run {} on commit", quick.join(" and "))
                }
                (false, true) => "Run the tests in CI".to_owned(),
                (false, false) => format!("Run {} in CI", names.join(" and ")),
            },
            why: format!(
                "The project has {}, but no hook or CI job runs {}.",
                names.join(" and "),
                if names.len() == 1 { "it" } else { "them" }
            ),
            possible: None,
            fix,
        };
        let seen = self.loading(&super::harnesses(self.rows.iter().copied()), None);
        self.setup_finding(RuleId::NoGuardrail, "scripts", said, seen, "no check")
    }

    fn broken_guardrail(
        &self,
        root: &Path,
        rails: &guardrails::Guardrails,
        index: &mut FileIndex,
    ) -> Vec<SetupFinding> {
        let mut files: BTreeMap<String, Vec<guardrails::Broken>> = BTreeMap::new();
        for call in rails.broken(root, index) {
            files.entry(call.file.clone()).or_default().push(call);
        }
        let mut out = vec![];
        for (file, calls) in files {
            let text = fs::read_to_string(root.join(&file)).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let mut fix = Fix::new(FixKind::Check, "").target(file.clone());
            let mut left = vec![];
            for call in &calls {
                let line = lines.get(call.line - 1).copied().unwrap_or_default();
                match &call.moved {
                    Some(moved) if line.contains(&call.name) => {
                        fix = fix.edit(
                            file.clone(),
                            Change::ReplaceLines {
                                first: call.line,
                                old: vec![line.to_owned()],
                                new: vec![line.replace(&call.name, moved)],
                            },
                        );
                    }
                    _ => left.push(format!("line {} (`{}`)", call.line, call.name)),
                }
            }
            fix.text = match (fix.edits.is_empty(), left.is_empty()) {
                (_, true) => "Call the script where it is now.".to_owned(),
                (true, false) => {
                    format!(
                        "Bring back what it calls, or remove the call: {}.",
                        left.join("; ")
                    )
                }
                (false, false) => format!(
                    "Call the script where it is now. Then repair or remove {}.",
                    left.join("; ")
                ),
            };
            let names: BTreeSet<String> = calls.iter().map(|c| format!("`{}`", c.name)).collect();
            let names: Vec<String> = names.into_iter().collect();
            let said = Said {
                title: format!("Repair {file}"),
                why: format!(
                    "It calls {}, which {} not exist.",
                    names.join(" and "),
                    if names.len() == 1 { "does" } else { "do" }
                ),
                possible: None,
                fix,
            };
            let seen = self.loading(&super::harnesses(self.rows.iter().copied()), None);
            out.extend(self.setup_finding(
                RuleId::BrokenGuardrail,
                &file,
                said,
                seen,
                "broken check",
            ));
        }
        out
    }

    // ── subagents ────────────────────────────────────────────────────────────

    /// Subagents that read what the session that started them read too.
    pub(super) fn repeated_reads(&self) -> Result<Option<SetupFinding>> {
        let mut seen = vec![];
        for row in self.rows {
            let Some(tokens) = reads_again(self.setting.repeated, row.id) else {
                continue;
            };
            let waste = Waste {
                entered: tokens,
                ..Waste::default()
            };
            seen.push(self.seen(
                row,
                weigh(&waste, &self.setting.core.prices.weights(main_model(row))),
                0,
            ));
        }
        if seen.is_empty() || !self.enough(RuleId::CostlySubagent, &seen) {
            return Ok(None);
        }
        let shown = seen
            .iter()
            .take(EVIDENCE)
            .map(|s| {
                let n = self.setting.repeated[&s.row.id].0;
                evidence(s.row, None, format!("{n} files read twice"))
            })
            .collect();
        let line = "Give a subagent the paths and facts you already found, in its task.".to_owned();
        let said = Said {
            title: "Pass on what was already read to subagents".to_owned(),
            why: "Subagents read 3 or more of the files that the session that started them reads \
                  too."
                .to_owned(),
            possible: Some("A subagent may need the whole file for a task of its own."),
            fix: self.agent_line(
                Fix::new(FixKind::Rule, "Put what is known in the subagent's task."),
                WORKING,
                line,
                &seen,
            ),
        };
        let mut finding = self.finding(RuleId::CostlySubagent, REPEATED_READS, said, &seen, shown);
        finding.claim.read_again = seen.iter().map(|s| (s.row.id, s.weighted)).collect();
        Ok(Some(SetupFinding {
            finding,
            explains: vec![],
        }))
    }
}

/// Adds what another add-on cost to the same sessions.
fn merge<'a>(seen: &mut Vec<Seen<'a>>, more: Vec<Seen<'a>>) {
    for s in more {
        match seen.iter_mut().find(|a| a.row.id == s.row.id) {
            Some(same) => {
                same.known |= s.known;
                same.weighted += s.weighted;
                super::add(&mut same.usd, s.usd);
            }
            None => seen.push(s),
        }
    }
}

/// Removes lines from a file, those in a row as one change.
fn remove(mut fix: Fix, file: &str, lines: &[(usize, String)]) -> Fix {
    let mut at = 0;
    while at < lines.len() {
        let mut end = at + 1;
        while end < lines.len() && lines[end].0 == lines[end - 1].0 + 1 {
            end += 1;
        }
        fix = fix.edit(
            file,
            Change::ReplaceLines {
                first: lines[at].0,
                old: lines[at..end].iter().map(|(_, l)| l.clone()).collect(),
                new: vec![],
            },
        );
        at = end;
    }
    fix
}
