//! The rules on agent files, hooks and corrections: a case that fires, one just under the limit
//! and one that must stay silent for each.

mod common;

use aioptim_core::{Change, FixKind, RuleId};
use common::{Machine, Transcript};

const RULE: &str = "Read the docs in the folder you work in before you start.";

/// An agent file over 2,000 tokens, whose release section names a file and a command.
fn long_file() -> String {
    let filler = |n: usize| format!("{RULE}\n").repeat(n);
    format!(
        "# Shop\n\n{}\n## Release\n\nRun `cargo xtask dist` and edit `docs/releases.md`.\n{}\n\
         ## Style\n\nShort names.\n",
        filler(90),
        filler(12)
    )
}

fn works(t: &mut Transcript) {
    t.edit("src/a.rs").bash("cargo test", 5, "ok").calls(1);
}

// ── sprawl ───────────────────────────────────────────────────────────────────

#[test]
fn a_long_section_that_no_session_needs_is_moved_to_a_doc() {
    let m = Machine::new();
    m.write("CLAUDE.md", &long_file());
    m.times(10, works);
    let f = m.finding(RuleId::Sprawl);
    assert_eq!(f.title, "Move “Release” out of CLAUDE.md");
    assert!(f.why.contains("0 of 10 sessions"), "{}", f.why);
    assert!(f.possible.is_some());
    assert!(f.fix.always_loaded < 0 && f.saving.tokens.unwrap() > 0);
    let [cut, doc] = f.fix.edits.as_slice() else {
        panic!("{:#?}", f.fix.edits);
    };
    let Change::ReplaceLines { first, old, new } = &cut.change else {
        panic!("{cut:#?}");
    };
    assert_eq!((*first, old.len()), (94, 15));
    assert_eq!(
        new.last().unwrap(),
        "Before work on this, read `docs/release.md`."
    );
    assert_eq!(doc.file, "docs/release.md");
    assert!(matches!(&doc.change, Change::CreateFile { text }
        if text.starts_with("# Release\n") && text.contains("cargo xtask dist")));
}

#[test]
fn a_section_used_in_over_a_tenth_of_the_sessions_stays() {
    let m = Machine::new();
    m.write("CLAUDE.md", &long_file());
    m.times(9, works);
    assert!(m.findings(RuleId::Sprawl).is_empty(), "too few sessions");
    for id in ["r1", "r2"] {
        let mut t = m.session(id);
        t.bash("cargo xtask dist --dry-run", 5, "ok");
        works(&mut t);
        t.save(m.home.path());
    }
    assert!(m.findings(RuleId::Sprawl).is_empty(), "2 of 11 use it");
}

#[test]
fn a_short_file_is_no_sprawl() {
    let m = Machine::new();
    m.write(
        "CLAUDE.md",
        &long_file().replace(&format!("{RULE}\n").repeat(90), ""),
    );
    m.times(12, works);
    assert!(m.findings(RuleId::Sprawl).is_empty());
}

// ── duplicate ────────────────────────────────────────────────────────────────

const SHARED: [&str; 3] = [
    "- Money is counted in cents, as integers.",
    "- Dates are stored in UTC, as ISO strings.",
    "- Public functions have a doc comment.",
];

#[test]
fn three_lines_in_two_loaded_files_are_a_duplicate() {
    let m = Machine::new();
    m.write("AGENTS.md", &format!("# Shop\n\n{}\n", SHARED.join("\n")));
    let claude = format!("@AGENTS.md\n\n# Claude\n\n{}\n", SHARED.join("\n"));
    m.write("CLAUDE.md", &claude);
    m.twice(works);
    let f = m.finding(RuleId::Duplicate);
    assert_eq!(
        f.title,
        "Keep one copy of the lines in AGENTS.md and CLAUDE.md"
    );
    assert_eq!(f.fix.edits.len(), 1);
    assert_eq!(f.fix.edits[0].file, "CLAUDE.md");
    assert_eq!(
        f.fix.edits[0].change,
        Change::ReplaceLines {
            first: 5,
            old: SHARED.map(str::to_owned).to_vec(),
            new: vec![]
        }
    );
}

#[test]
fn two_shared_lines_or_a_file_that_is_not_loaded_are_no_duplicate() {
    let m = Machine::new();
    m.write("AGENTS.md", &format!("# Shop\n\n{}\n", SHARED.join("\n")));
    m.write(
        "CLAUDE.md",
        &format!("@AGENTS.md\n\n{}\n", SHARED[..2].join("\n")),
    );
    m.twice(works);
    assert!(m.findings(RuleId::Duplicate).is_empty());
    // Claude Code only reads AGENTS.md when CLAUDE.md imports it.
    m.write("CLAUDE.md", &format!("# Shop\n\n{}\n", SHARED.join("\n")));
    assert!(m.findings(RuleId::Duplicate).is_empty());
}

// ── cached lookup ────────────────────────────────────────────────────────────

const PACKAGE: &str = r#"{"scripts": {"build": "tsc", "test": "vitest", "lint": "eslint ."}}"#;

#[test]
fn a_list_of_the_projects_scripts_is_a_cached_lookup() {
    let m = Machine::new();
    m.write("package.json", PACKAGE);
    m.write(
        "CLAUDE.md",
        "# Shop\n\n- `npm run build`: build it\n- `npm test`: run the tests\n- `npm run lint`\n",
    );
    m.twice(works);
    let f = m.finding(RuleId::CachedLookup);
    assert_eq!(f.title, "Cut 3 lines the repo already says from CLAUDE.md");
    assert!(f.possible.is_some() && f.fix.always_loaded < 0);
    assert!(matches!(&f.fix.edits[0].change,
        Change::ReplaceLines { first: 3, old, new } if old.len() == 3 && new.is_empty()));
}

#[test]
fn two_scripts_or_lines_that_explain_more_are_no_cached_lookup() {
    let m = Machine::new();
    m.write("package.json", PACKAGE);
    m.write(
        "CLAUDE.md",
        "# Shop\n\n- `npm run build`: build it\n- `npm test`: run the tests\n\
         - `npm run lint`: it fails on Windows until the paths are normalised\n",
    );
    m.twice(works);
    assert!(m.findings(RuleId::CachedLookup).is_empty());
}

// ── bare prohibition ─────────────────────────────────────────────────────────

#[test]
fn a_line_that_only_forbids_is_a_finding() {
    let m = Machine::new();
    m.write(
        "CLAUDE.md",
        "# Shop\n\n- Never mock the database.\n- Money is counted in cents.\n",
    );
    m.twice(works);
    let f = m.finding(RuleId::BareProhibition);
    assert_eq!(f.saving.tokens, None, "nobody counted it");
    assert_eq!(f.title, "Say what to do instead, in CLAUDE.md");
    assert!(f.fix.text.contains("line 3 (“Never mock the database.”)"));
    assert!(f.possible.is_some() && f.fix.edits.is_empty() && f.fix.brief.is_some());
}

#[test]
fn a_prohibition_with_a_target_is_fine() {
    let m = Machine::new();
    m.write(
        "CLAUDE.md",
        "# Shop\n\n- Never mock the database: tests start a real one.\n\
         - Don't push to main. Open a pull request instead.\n\n\
         ```sh\nnever\n```\n",
    );
    m.twice(works);
    assert!(m.findings(RuleId::BareProhibition).is_empty());
}

// ── unread pointer ───────────────────────────────────────────────────────────

fn searches(t: &mut Transcript, doc: Option<&str>) {
    if let Some(doc) = doc {
        t.read(doc, 500);
    }
    for i in 0..15 {
        t.read(&format!("lib/f{i}.rs"), 3000);
    }
    t.edit("src/billing/tax.rs").calls(1);
}

#[test]
fn a_doc_that_names_the_folder_and_is_never_opened_is_an_unread_pointer() {
    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n\nSee `docs/areas.md`.\n");
    m.write(
        "docs/areas.md",
        "# Areas\n\n- Taxes: `src/billing/tax.rs`\n",
    );
    m.twice(|t| searches(t, None));
    let f = m.finding(RuleId::UnreadPointer);
    assert_eq!(f.title, "Say when to read docs/areas.md");
    assert!(f
        .fix
        .diff
        .iter()
        .any(|l| format!("{l:?}").contains("`src/billing/`")));
    // One finding for one cause.
    assert!(m.findings(RuleId::LongSearch).is_empty());
}

#[test]
fn a_doc_that_was_opened_or_names_another_folder_is_fine() {
    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n\nSee `docs/areas.md`.\n");
    m.write(
        "docs/areas.md",
        "# Areas\n\n- Taxes: `src/billing/tax.rs`\n",
    );
    m.twice(|t| searches(t, Some("docs/areas.md")));
    assert!(m.findings(RuleId::UnreadPointer).is_empty());
    assert_eq!(m.findings(RuleId::LongSearch).len(), 1);

    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n\nSee `docs/areas.md`.\n");
    m.write("docs/areas.md", "# Areas\n\n- Names: `src/users/name.rs`\n");
    m.twice(|t| searches(t, None));
    assert!(m.findings(RuleId::UnreadPointer).is_empty());
}

// ── no guardrail ─────────────────────────────────────────────────────────────

fn repo(package: &str) -> Machine {
    let m = Machine::new();
    m.write(".git/HEAD", "ref: refs/heads/main");
    m.write("package.json", package);
    m.twice(works);
    m
}

#[test]
fn checks_that_nothing_runs_are_a_missing_guardrail() {
    let m = repo(PACKAGE);
    let f = m.finding(RuleId::NoGuardrail);
    assert_eq!(f.saving.tokens, None, "nobody counted it");
    assert_eq!(f.title, "Run `lint` on commit");
    assert_eq!(f.fix.kind, FixKind::Check);
    assert!(f.fix.text.contains("Leave `npm run test` to a CI job"));
    // No hook manager to write to: the agent gets a brief.
    assert!(f.fix.edits.is_empty() && f.fix.brief.is_some());

    m.write(".husky/pre-push", "echo pushing\n");
    let f = m.finding(RuleId::NoGuardrail);
    assert_eq!(f.fix.edits[0].file, ".husky/pre-commit");
    assert_eq!(
        f.fix.edits[0].change,
        Change::Append {
            lines: vec!["npm run lint".into()]
        }
    );
}

#[test]
fn checks_that_ci_runs_and_projects_without_any_have_no_finding() {
    let m = repo(PACKAGE);
    m.write(
        ".github/workflows/ci.yml",
        "jobs:\n  check:\n    steps:\n      - run: npm test\n      - run: npx eslint .\n",
    );
    assert!(m.findings(RuleId::NoGuardrail).is_empty());

    let m = repo(
        r#"{"scripts": {"start": "node .", "test": "echo \"Error: no test specified\" && exit 1"}}"#,
    );
    assert!(m.findings(RuleId::NoGuardrail).is_empty());
}

// ── broken guardrail ─────────────────────────────────────────────────────────

#[test]
fn a_hook_that_calls_a_missing_script_is_repaired() {
    let m = repo(PACKAGE);
    m.write("tools/checks/names.sh", "exit 0\n");
    m.write(
        ".husky/pre-commit",
        "npm run lint\nsh scripts/names.sh\nnpm run typecheck\n",
    );
    let f = m.finding(RuleId::BrokenGuardrail);
    assert_eq!(f.saving.tokens, None, "nobody counted it");
    assert_eq!(f.title, "Repair .husky/pre-commit");
    assert!(
        f.fix.text.contains("line 3 (`typecheck`)"),
        "{}",
        f.fix.text
    );
    assert_eq!(
        f.fix.edits[0].change,
        Change::ReplaceLines {
            first: 2,
            old: vec!["sh scripts/names.sh".into()],
            new: vec!["sh tools/checks/names.sh".into()]
        }
    );
}

#[test]
fn a_hook_whose_scripts_exist_or_are_optional_is_fine() {
    let m = repo(PACKAGE);
    m.write("scripts/names.sh", "exit 0\n");
    m.write(
        ".husky/pre-commit",
        "npm run lint\nsh scripts/names.sh\nnpm run types --if-present\n# npm run gone\n\
         node dist/check.js\n",
    );
    assert!(m.findings(RuleId::BrokenGuardrail).is_empty());
}

// ── late check ───────────────────────────────────────────────────────────────

fn commits_then(t: &mut Transcript, edit_between: bool) {
    t.edit("src/a.rs").bash("git commit -am work", 2, "ok");
    if edit_between {
        t.edit("src/b.rs");
    }
    t.fail("cargo clippy --all", 20, "error: unused variable");
    t.edit("src/a.rs").calls(1);
}

#[test]
fn a_check_that_fails_right_after_the_commit_moves_to_the_commit() {
    let m = Machine::new();
    m.twice(|t| commits_then(t, false));
    let f = m.finding(RuleId::LateCheck);
    assert_eq!(f.title, "Run `cargo clippy` on commit");
    assert_eq!(f.evidence[0].label, "failed after 1 commit");
    assert_eq!(f.fix.kind, FixKind::Check);

    m.write(".husky/pre-commit", "cargo clippy -- -D warnings\n");
    assert!(m.findings(RuleId::LateCheck).is_empty());
}

#[test]
fn a_check_that_fails_on_newer_work_is_not_late() {
    let m = Machine::new();
    m.twice(|t| commits_then(t, true));
    assert!(m.findings(RuleId::LateCheck).is_empty());
    let m = Machine::new();
    m.twice(|t| {
        t.edit("src/a.rs").bash("git commit -am work", 2, "ok");
        t.fail("cargo test", 20, "test a ... FAILED").calls(1);
    });
    assert!(m.findings(RuleId::LateCheck).is_empty());
}

// ── corrections ──────────────────────────────────────────────────────────────

fn told(m: &Machine, id: &str, text: &str) {
    let mut t = m.session(id);
    t.calls(1).prompt(text).calls(1);
    t.save(m.home.path());
}

#[test]
fn the_same_correction_in_2_sessions_is_a_finding() {
    let m = Machine::new();
    told(&m, "a", "No, don't mock the postgres database in tests.");
    assert!(m.findings(RuleId::RepeatedCorrection).is_empty());
    told(
        &m,
        "b",
        "Looks good. But you should not mock the postgres database.",
    );
    let f = m.finding(RuleId::RepeatedCorrection);
    assert_eq!(f.saving.tokens, None, "nobody counted it");
    assert!(
        f.title.contains("mock the postgres database"),
        "{}",
        f.title
    );
    assert_eq!(f.sessions, 2);
    assert_eq!(f.fix.target.as_deref(), Some("CODING_STANDARDS.md"));
    assert!(f.possible.is_some() && f.fix.brief.is_some());
    assert!(!f.global);
}

#[test]
fn a_task_a_question_and_another_correction_are_no_repeat() {
    let m = Machine::new();
    for id in ["a", "b"] {
        let mut t = Transcript::new(id, &m.project(), 1);
        // The first prompt gives the task.
        t.prompt("Don't mock the postgres database.").calls(1);
        t.prompt("Why should we never mock the postgres database?");
        t.calls(1).save(m.home.path());
    }
    told(&m, "c", "No, never rename exported billing helpers.");
    told(&m, "d", "Don't write essays in commit messages.");
    assert!(m.findings(RuleId::RepeatedCorrection).is_empty());
}

#[test]
fn a_correction_in_two_projects_belongs_to_the_global_setup() {
    let m = Machine::new();
    let text = "Don't write long commit messages.";
    told(&m, "a", text);
    let mut t = Transcript::new("b", &m.home.path().join("code/other"), 1);
    t.calls(1).prompt(text).calls(1).save(m.home.path());
    let report = m.report();
    assert!(report
        .projects
        .iter()
        .flat_map(|p| &p.findings)
        .all(|f| f.rule != RuleId::RepeatedCorrection));
    let global = report.global.unwrap();
    let f = &global.findings[0];
    assert_eq!((f.rule, f.sessions), (RuleId::RepeatedCorrection, 2));
}

fn block(lines: usize) -> String {
    (1..=lines)
        .map(|n| format!("Step {n}: check part {n} of the shop.\n"))
        .collect()
}

#[test]
fn ten_lines_pasted_in_3_sessions_become_a_skill() {
    let m = Machine::new();
    for (id, before) in [("a", "Please:\n"), ("b", "Once more\n\n"), ("c", "")] {
        told(&m, id, &format!("{before}{}", block(10)));
    }
    let f = m.finding(RuleId::RepeatedContext);
    assert_eq!(
        f.title,
        "Save the text you paste: “Step 1: check part 1 of the shop.”"
    );
    assert_eq!((f.fix.kind, f.sessions), (FixKind::Skill, 3));
}

#[test]
fn nine_lines_or_2_sessions_are_no_repeated_context() {
    let m = Machine::new();
    for id in ["a", "b", "c"] {
        told(&m, id, &format!("Task {id}\n{}", block(9)));
    }
    for id in ["d", "e"] {
        let other = block(12).replace("Step", "Rule");
        told(&m, id, &other);
    }
    assert!(m.findings(RuleId::RepeatedContext).is_empty());
}

// ── where a check goes ───────────────────────────────────────────────────────

/// The finding's title, and a file of the project after its missing checks were added.
fn guarded(package: &str, files: &[(&str, &str)], changed: &str) -> (String, String) {
    let m = repo(package);
    for (file, text) in files {
        m.write(file, text);
    }
    let core = m.open();
    let report = core.findings(&common::last_30_days()).unwrap();
    let f = report.findings().find(|f| f.rule == RuleId::NoGuardrail);
    let f = f.expect("a missing guardrail");
    core.apply(&core.preview(f).unwrap(), common::now())
        .unwrap();
    let left = m.findings(RuleId::NoGuardrail);
    assert!(left.iter().all(|f| !f.title.contains("lint")), "{left:#?}");
    let text = std::fs::read_to_string(m.project().join(changed)).unwrap();
    (f.title.clone(), text)
}

const LINT: &str = r#"{"scripts": {"lint": "eslint ."}}"#;

#[test]
fn a_check_goes_into_the_pre_commit_config() {
    let config = "repos:\n  - repo: https://github.com/psf/black\n    rev: 24.1.0\n    hooks:\n      - id: black\n\nci:\n  autofix_prs: false\n";
    let (title, text) = guarded(
        LINT,
        &[(".pre-commit-config.yaml", config)],
        ".pre-commit-config.yaml",
    );
    assert_eq!(title, "Run `lint` on commit");
    assert_eq!(
        text,
        "repos:\n  - repo: https://github.com/psf/black\n    rev: 24.1.0\n    hooks:\n      - id: black\n  \
         - repo: local\n    hooks:\n      - id: lint\n        name: npm run lint\n        \
         entry: npm run lint\n        language: system\n        pass_filenames: false\n\nci:\n  autofix_prs: false\n"
    );
}

#[test]
fn a_check_goes_into_the_hooks_of_package_json() {
    let package = "{\n  \"scripts\": {\"lint\": \"eslint .\"},\n  \"simple-git-hooks\": {\n    \"pre-commit\": \"npx lint-staged\"\n  }\n}\n";
    let (_, text) = guarded(package, &[], "package.json");
    assert_eq!(
        text,
        package.replace("npx lint-staged", "npx lint-staged && npm run lint")
    );
}

#[test]
fn a_check_goes_into_the_script_or_target_that_a_hook_runs() {
    let hook = ("githooks/pre-commit", "#!/bin/sh\nmake check\n");
    let make = "check: fmt ## all checks\n\t@echo ok\n\nfmt:\n\tgofmt -l .\n\nlint:\n\tgolangci-lint run\n";
    let (_, text) = guarded("{}", &[hook, ("Makefile", make)], "Makefile");
    assert_eq!(text, make.replace("check: fmt ##", "check: fmt lint ##"));

    let package = r#"{"scripts": {"check": "prettier --check .", "lint": "eslint ."}}"#;
    let hook = ("githooks/pre-commit", "npm run check\n");
    let (_, text) = guarded(package, &[hook], "package.json");
    assert_eq!(
        text,
        r#"{"scripts": {"check": "prettier --check . && npm run lint", "lint": "eslint ."}}"#
    );
}

#[test]
fn without_hooks_a_check_goes_into_the_job_that_has_its_tool() {
    let ci = "on: [push, pull_request]\njobs:\n  notes:\n    steps:\n      - run: echo hi\n  build:\n    steps:\n      - uses: actions/setup-node@v4\n      - run: |\n          npm ci\n          npm run build\n  after:\n    needs: build\n";
    let (title, text) = guarded(
        PACKAGE,
        &[(".github/workflows/ci.yml", ci)],
        ".github/workflows/ci.yml",
    );
    assert_eq!(title, "Run `lint` and `test` in CI");
    assert_eq!(
        text,
        ci.replace(
            "npm run build\n",
            "npm run build\n      - run: npm run lint\n      - run: npm run test\n"
        )
    );
}

#[test]
fn a_hook_that_leaves_early_gets_a_brief() {
    let m = repo(LINT);
    m.write(".husky/pre-commit", "npx lint-staged\nexit 0\n");
    let f = m.finding(RuleId::NoGuardrail);
    assert!(f.fix.edits.is_empty() && f.fix.brief.is_some());
}
