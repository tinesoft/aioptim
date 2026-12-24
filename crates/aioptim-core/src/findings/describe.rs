//! The words and the fix of a finding that comes from hits.

use std::path::Path;

use super::{clip, Said, Scope, Seen, MAX_TITLE};
use crate::command;
use crate::fix::{Change, Fix, FixKind, LineChange};
use crate::model::HarnessId;
use crate::redact::redact;
use crate::rules::{Hit, RuleId};
use crate::setup::checks::{self, Added};
use crate::setup::guardrails::{self, Guardrails};
use crate::setup::{self, addons};

const COMMANDS: &str = "Commands";
const PLACES: &str = "Where things are";
const WORKING: &str = "Working in this repo";

/// The title, the reason, and why it may be wrong.
pub(super) fn describe(hit: &Hit, scope: &Scope) -> (String, String, Option<&'static str>) {
    let subject = redact(&hit.subject);
    match hit.rule {
        RuleId::ReRead => (
            format!("Stop re-reading {subject}"),
            "The same lines are read again and again in one session, with no change in between."
                .to_owned(),
            None,
        ),
        RuleId::BigOutput => (
            format!("Shorten the output of `{subject}`"),
            "One result is over 10k tokens, and it is sent again with every later request."
                .to_owned(),
            if asks(hit) {
                Some("The task may need the whole result, such as a page of instructions.")
            } else {
                hit.shared
                    .then_some("Another command on the same line may have printed most of it.")
            },
        ),
        RuleId::WholeRead => (
            format!("Search {subject} instead of reading it whole"),
            format!(
                "It is read whole ({}), and stays in the context.",
                hit.label
            ),
            None,
        ),
        RuleId::RetryLoop => (
            format!("Fix what makes `{subject}` fail"),
            format!(
                "It fails 3 or more times with the same error, with no edit in between: {}",
                redact(hit.detail.as_deref().unwrap_or("unknown"))
            ),
            None,
        ),
        RuleId::SlowCommand => (
            if runs_hooks(&hit.subject) {
                format!("Speed up the hooks of `{subject}`")
            } else {
                format!("Run less with `{subject}`")
            },
            "It takes over a minute and runs 3 or more times in one session.".to_owned(),
            Some(
                "The time may include other commands on the same line, or waiting for permission.",
            ),
        ),
        RuleId::CacheBreak if hit.subject == "model change" => (
            "Choose the model before the first prompt".to_owned(),
            "Changing the model mid-session writes the whole context to the cache again."
                .to_owned(),
            None,
        ),
        RuleId::CacheBreak => (
            "Keep the session's setup unchanged".to_owned(),
            "The whole context was written to the cache again before the cache expired.".to_owned(),
            Some("The session does not record what changed."),
        ),
        RuleId::CacheGap => (
            "Finish a task before a long break".to_owned(),
            "The cache expired while the session waited for the next prompt, so the whole context \
             was written again."
                .to_owned(),
            None,
        ),
        RuleId::Marathon => (
            "Start a new session for a new task".to_owned(),
            "Over 150k tokens of earlier work are sent with every request of an unrelated task."
                .to_owned(),
            Some("Tasks are told apart by the files they touch; these two may belong together."),
        ),
        RuleId::OversizedModel => {
            let cheaper = scope
                .setting
                .prices
                .cheaper(&hit.subject)
                .map_or("", |(name, _)| name);
            (
                format!("Try {cheaper} for short sessions"),
                format!("{subject} does sessions of a few calls that change one file at most."),
                Some("A short session can still hold a hard question."),
            )
        }
        RuleId::CostlySubagent => (
            format!("Give the `{subject}` subagent a narrower task"),
            "It only searches and reads, and takes in over 20 times more than it returns."
                .to_owned(),
            Some("Reading a lot to return a little can be what it was asked to do."),
        ),
        RuleId::LongSearch => (
            format!("Point to {subject}"),
            "15 or more search and read calls come before the first edit, which is in this folder \
             each time."
                .to_owned(),
            None,
        ),
        RuleId::EditRevert => (
            format!("Explain the constraint in {subject}"),
            "It is edited, then put back as it was, 2 or more times in one session.".to_owned(),
            Some("Breaking a file on purpose, to see a test fail, looks the same."),
        ),
        RuleId::EmptySearch => (
            "Name things the way the code does".to_owned(),
            "5 or more searches in one session find nothing before the first edit.".to_owned(),
            None,
        ),
        RuleId::SerialCalls => (
            "Read several files in one step".to_owned(),
            "4 or more files are read one by one, and each read sends the whole context again."
                .to_owned(),
            Some("A read may depend on what the one before it showed."),
        ),
        RuleId::ApprovalWait => (
            format!("Allow `{subject}` without asking"),
            "It can only read, but it waits for your permission in session after session."
                .to_owned(),
            None,
        ),
        RuleId::LateCheck => (
            format!("Run `{subject}` on commit"),
            "It finds errors right after a commit, so the agent has to fix and commit again."
                .to_owned(),
            None,
        ),
        RuleId::RepeatedCorrection => (
            format!(
                "Write down a correction you repeat: “{}”",
                clip(&redact(hit.detail.as_deref().unwrap_or("")), MAX_TITLE)
            ),
            "You correct the agent in similar words in several sessions.".to_owned(),
            Some("Only the words are compared, so the corrections may be about different things."),
        ),
        RuleId::RepeatedContext => (
            format!(
                "Save the text you paste: “{}”",
                clip(&redact(hit.detail.as_deref().unwrap_or("")), MAX_TITLE)
            ),
            "The same block of 10 or more lines is pasted into several sessions.".to_owned(),
            None,
        ),
        // These come from the setup or the retro, not from hits.
        RuleId::UnusedMcp
        | RuleId::UnusedSkill
        | RuleId::Sprawl
        | RuleId::Duplicate
        | RuleId::CachedLookup
        | RuleId::StaleLine
        | RuleId::BareProhibition
        | RuleId::UnreadPointer
        | RuleId::NoGuardrail
        | RuleId::BrokenGuardrail
        | RuleId::NoOp
        | RuleId::CodingStandard
        | RuleId::MissingAccess
        | RuleId::VagueStart => (String::new(), String::new(), None),
    }
}

/// Whether a big output came from a tool that takes a request, such as one of an MCP server.
fn asks(hit: &Hit) -> bool {
    hit.detail.is_some() && !hit.subject.eq_ignore_ascii_case("webfetch")
}

/// Git itself is quick: a slow commit or push is its hooks.
fn runs_hooks(command: &str) -> bool {
    matches!(command, "git commit" | "git push")
}

/// `None` when the setup already has the fix.
pub(super) fn fix(hit: &Hit, scope: &Scope, seen: &[Seen]) -> Option<Fix> {
    let subject = redact(&hit.subject);
    let file = scope.root.map(setup::instructions_file);
    let line = |kind, text: &str, heading: &str, line: String| {
        scope.agent_line(Fix::new(kind, text), heading, line, seen)
    };
    Some(match hit.rule {
        RuleId::ReRead | RuleId::WholeRead => line(
            FixKind::Pointer,
            "Tell the agent how to find its way in this file.",
            PLACES,
            format!("`{subject}`: search it for the part you need, then read only those lines."),
        ),
        RuleId::BigOutput if asks(hit) => line(
            FixKind::Rule,
            "Ask for less in each call.",
            COMMANDS,
            format!("`{subject}`: filter or limit the request to what the task needs."),
        ),
        RuleId::BigOutput if subject.eq_ignore_ascii_case("webfetch") => line(
            FixKind::Rule,
            "Fetch a smaller page.",
            COMMANDS,
            format!(
                "With {subject}, open the page that holds the answer, not a full reference or an \
                 index."
            ),
        ),
        RuleId::BigOutput
            if matches!(&*subject.to_lowercase(), "grep" | "glob" | "ls" | "list") =>
        {
            line(
                FixKind::Rule,
                "Ask for file names first.",
                COMMANDS,
                format!(
                    "With {subject}, name a folder or file type, and list files before content."
                ),
            )
        }
        RuleId::BigOutput => line(
            FixKind::Rule,
            "Send the output to a file and read the end. A quiet flag is better, if it has one.",
            COMMANDS,
            format!("`{subject}`: write the output to a file, then read the lines you need."),
        ),
        RuleId::RetryLoop => Fix::new(
            FixKind::Check,
            format!(
                "Have `{subject}` start what it needs, or stop at once with the real reason. \
                 A script or a pre-check does this without costing tokens."
            ),
        ),
        RuleId::SlowCommand if runs_hooks(&hit.subject) => Fix::new(
            FixKind::Check,
            "If a Git hook takes the time, have it check only what changed, and leave the full \
             run to CI.",
        ),
        RuleId::SlowCommand => line(
            FixKind::Rule,
            "Limit it to what changed.",
            COMMANDS,
            format!("`{subject}`: run it on what you changed, and in full once at the end."),
        ),
        RuleId::CacheBreak if hit.subject == "model change" => Fix::new(
            FixKind::Habit,
            "Pick the model at the start, or open a new session to change it.",
        ),
        RuleId::CacheBreak => Fix::new(
            FixKind::Habit,
            "Set up MCP servers, tools and the model before you start, and leave them alone.",
        ),
        RuleId::CacheGap => Fix::new(
            FixKind::Habit,
            "End the task before you leave, and start a new session when you come back. To go on \
             with a long session, compact it first.",
        ),
        RuleId::Marathon => Fix::new(
            FixKind::Habit,
            "Clear the context, or open a new session, once the first task is done.",
        ),
        RuleId::OversizedModel => oversized(hit, scope),
        RuleId::CostlySubagent => line(
            FixKind::Rule,
            "Tell it what to look for, and where.",
            WORKING,
            format!(
                "Give a `{subject}` subagent one question and the folders to look in, and pass on \
                 what you already read."
            ),
        ),
        RuleId::LongSearch => Fix::new(
            FixKind::Pointer,
            format!(
                "Look at what `{subject}/` holds. Under “{PLACES}”, add a line that says what it \
                 is for, and when to look there first."
            ),
        )
        .target(file.unwrap_or("AGENTS.md")),
        RuleId::EditRevert => Fix::new(
            FixKind::Pointer,
            format!(
                "Find out why the edits were undone. Write the reason in a comment or an existing \
                 doc, and add a line that says to read it before editing `{subject}`."
            ),
        )
        .target(file.unwrap_or("AGENTS.md")),
        RuleId::EmptySearch => Fix::new(
            FixKind::Pointer,
            "Look at what these sessions searched for. Add a line that gives the name the code \
             uses, and the folder it is in.",
        )
        .target(file.unwrap_or("AGENTS.md")),
        RuleId::SerialCalls => line(
            FixKind::Rule,
            "Ask for the reads together.",
            WORKING,
            "Read all the files you already know you need in one step.".to_owned(),
        ),
        RuleId::ApprovalWait => return approval(hit, scope),
        RuleId::LateCheck => return late_check(hit, scope),
        RuleId::RepeatedCorrection => Fix::new(
            FixKind::Rule,
            "If a lint rule or a hook can check it, add that. Otherwise write what you want in \
             CODING_STANDARDS.md, which costs nothing until a review.",
        )
        .target("CODING_STANDARDS.md"),
        RuleId::RepeatedContext => Fix::new(
            FixKind::Skill,
            "Save the text as a skill, or as a doc with a line that says when to read it. It then \
             loads only when it is needed.",
        ),
        RuleId::UnusedMcp
        | RuleId::UnusedSkill
        | RuleId::Sprawl
        | RuleId::Duplicate
        | RuleId::CachedLookup
        | RuleId::StaleLine
        | RuleId::BareProhibition
        | RuleId::UnreadPointer
        | RuleId::NoGuardrail
        | RuleId::BrokenGuardrail
        | RuleId::NoOp
        | RuleId::CodingStandard
        | RuleId::MissingAccess
        | RuleId::VagueStart => return None,
    })
}

/// A default model when most sessions are short, and a habit when only some are.
fn oversized(hit: &Hit, scope: &Scope) -> Fix {
    let cheaper = scope
        .setting
        .prices
        .cheaper(&hit.subject)
        .map_or("", |(name, _)| name);
    let of_model = scope
        .rows
        .iter()
        .filter(|r| r.session == r.root && super::main_model(r) == hit.subject);
    let (mut short, mut all) = (0, 0);
    for row in of_model {
        all += 1;
        short += usize::from(row.hits.iter().any(|h| h.rule == RuleId::OversizedModel));
    }
    let claude = scope.rows.iter().all(|r| r.harness == HarnessId::Cla);
    if claude && scope.root.is_some() && short * 2 > all {
        return Fix::new(
            FixKind::Config,
            format!("Most sessions here are short. Start on {cheaper}, and switch for hard tasks."),
        )
        .edit(
            ".claude/settings.local.json",
            Change::SetKey {
                path: vec!["model".to_owned()],
                value: cheaper.to_owned(),
            },
        );
    }
    Fix::new(
        FixKind::Habit,
        format!("Pick {cheaper} at the start of a quick question or a small change."),
    )
}

fn approval(hit: &Hit, scope: &Scope) -> Option<Fix> {
    if addons::allowed(scope.setting.env, scope.root, &hit.subject) {
        return None;
    }
    let fix = Fix::new(
        FixKind::Config,
        "Add it to the commands that run without a question.",
    );
    let claude = scope.rows.iter().any(|r| r.harness == HarnessId::Cla);
    Some(if claude && scope.root.is_some() {
        fix.edit(
            ".claude/settings.json",
            Change::AddToList {
                path: vec!["permissions".to_owned(), "allow".to_owned()],
                value: format!("Bash({}:*)", hit.subject),
            },
        )
    } else {
        fix
    })
}

fn late_check(hit: &Hit, scope: &Scope) -> Option<Fix> {
    let root = scope.root?;
    let rails = guardrails::read(root);
    if rails.on_commit(&hit.subject) {
        return None;
    }
    let command = match hit.subject.as_str() {
        "cargo clippy" => "cargo clippy --all-targets -- -D warnings",
        "cargo fmt" => "cargo fmt --all -- --check",
        "eslint" => "npx eslint .",
        "prettier" => "npx prettier --check .",
        "tsc" => "npx tsc --noEmit",
        "ruff" | "ruff check" => "ruff check .",
        "mypy" => "mypy .",
        other => other,
    };
    debug_assert!(command::is_check(&hit.subject));
    let text = "Move the check to the commit, where it costs no tokens and can't be forgotten.";
    Some(on_commit(root, &rails, text, &[command.to_owned()]))
}

/// A fix that runs `commands` before each commit: a brief when the project has no hooks that
/// aioptim can write.
fn on_commit(root: &Path, rails: &Guardrails, text: &str, commands: &[String]) -> Fix {
    match checks::on_commit(root, rails, commands) {
        Some(added) => written(text, added),
        None => Fix::new(FixKind::Check, format!("{text} {}", by_hand(commands))),
    }
}

/// What to do where aioptim can't write the check.
pub(super) fn by_hand(commands: &[String]) -> String {
    let list: Vec<String> = commands.iter().map(|c| format!("`{c}`")).collect();
    format!(
        "Run {} from the project's Git hook, or from a CI job when it has no hooks.",
        list.join(" and ")
    )
}

pub(super) fn written(text: &str, added: Added) -> Fix {
    let text = [Some(text.to_owned()), added.note];
    let text: Vec<String> = text.into_iter().flatten().collect();
    let fix = Fix::new(FixKind::Check, text.join(" "));
    let edits = added.edits.into_iter();
    edits.fold(fix, |fix, (file, change)| fix.edit(file, change))
}

/// The check to use when a line in `files` didn't help: it can't be ignored.
pub(super) fn stronger(rule: RuleId, said: &Said, files: &[String]) -> Option<Fix> {
    let check = match rule {
        RuleId::ReRead | RuleId::WholeRead => {
            "Add a hook that runs before a file is read. For this file, it refuses a read without \
             a line range, and says to search first."
        }
        RuleId::BigOutput => {
            "Add a hook that runs before this command or tool. It refuses a call that doesn't limit \
             its output, and says how to limit it. A script that prints only the failures does the \
             same for a command."
        }
        RuleId::SlowCommand => {
            "Add a script that runs it only on what changed, and a hook that refuses the full run \
             and names the script."
        }
        RuleId::CostlySubagent => {
            "Add a hook that runs before a subagent starts. It refuses a task that names no file or \
             folder, and asks for what is already known."
        }
        RuleId::LongSearch | RuleId::UnreadPointer => {
            "Add a hook that runs before a search, and answers the first one of a session with this \
             pointer."
        }
        RuleId::SerialCalls => {
            "Add a hook that counts the reads made one after the other, and says to read files \
             together after the third."
        }
        _ => return None,
    };
    let line = said
        .fix
        .diff
        .iter()
        .chain(&said.fix.lines())
        .find_map(|l| match l {
            LineChange::Add(l) => Some(l.clone()),
            LineChange::Remove(_) => None,
        });
    Some(Fix::new(
        FixKind::Check,
        format!(
            "The line in {} didn't change it. {check} Then remove the line, which costs tokens in \
             every session: “{}”",
            files.join(" and "),
            line.unwrap_or_default()
        ),
    ))
}

/// A title and a reason without the words of a session that `describe` puts in some of them.
pub(super) fn without_quotes(rule: RuleId, title: &str, why: &str) -> (String, String) {
    let before = |text: &str, sign: &str| match text.split_once(sign) {
        Some((before, _)) => before.to_owned(),
        None => text.to_owned(),
    };
    match rule {
        RuleId::RepeatedCorrection | RuleId::RepeatedContext => {
            (before(title, ": “"), why.to_owned())
        }
        RuleId::RetryLoop => (title.to_owned(), before(why, ": ") + "."),
        _ => (title.to_owned(), why.to_owned()),
    }
}
