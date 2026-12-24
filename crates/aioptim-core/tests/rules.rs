//! Each rule: a session that fires it, one just under its limit, and one that must stay silent.

mod common;

use aioptim_core::{FixKind, Impact, LineChange, RuleId};
use common::{output, Machine};
use serde_json::json;

// ── re-read ──────────────────────────────────────────────────────────────────

#[test]
fn reading_the_same_file_three_times_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.read("db/schema.sql", 5000)
            .read("db/schema.sql", 5000)
            .read("db/schema.sql", 5000)
            .calls(2);
    });
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.title, "Stop re-reading db/schema.sql");
    assert_eq!(f.sessions, 2);
    assert_eq!(f.evidence.len(), 2);
    assert_eq!(f.evidence[0].label, "read 3×");
    assert_eq!(f.evidence[0].title.as_deref(), Some("please do s1"));
    assert_eq!(f.fix.kind, FixKind::Pointer);
    assert_eq!(f.fix.target.as_deref(), Some("AGENTS.md"));
    // The new line, 33 tokens, and the 5 that link to AGENTS.md are written once and read on 4
    // later calls in both sessions.
    let line = 38.0 * (1.25 + 4.0 * 0.05) * 2.0;
    // The second read is written once (1.25) and read from the cache on two later calls (0.05
    // each); the third is written once and read once. Two sessions.
    let each = 5000.0 * (1.25 + 2.0 * 0.05) + 5000.0 * (1.25 + 0.05);
    assert_eq!(f.saving.tokens, Some((each * 2.0 - line) as u64));
    assert_eq!(f.impact, Impact::High);
}

#[test]
fn two_reads_are_not_a_loop() {
    let m = Machine::new();
    m.twice(|t| {
        t.read("a.rs", 5000).read("a.rs", 5000).calls(2);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn reading_again_after_an_edit_or_a_compaction_is_fine() {
    let m = Machine::new();
    m.twice(|t| {
        t.read("a.rs", 5000).read("a.rs", 5000).edit("a.rs");
        t.read("a.rs", 5000).read("a.rs", 5000);
        t.record(json!({"type": "system", "subtype": "compact_boundary"}));
        t.record(json!({"type": "user", "isCompactSummary": true,
            "message": {"role": "user", "content": "This session is being continued"}}));
        t.read("a.rs", 5000).read("a.rs", 5000).calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

#[test]
fn reading_again_after_a_shell_command_changed_the_file_is_fine() {
    for how in ["changedFiles", "createdFiles", "deletedFiles"] {
        let m = Machine::new();
        m.twice(|t| {
            t.read("a.rs", 5000).read("a.rs", 5000);
            t.bash_change("./generate.sh", how, "a.rs");
            t.read("a.rs", 5000).calls(1);
        });
        assert!(m.findings(RuleId::ReRead).is_empty(), "{how}");
    }
}

#[test]
fn reading_different_parts_of_a_file_is_fine() {
    let m = Machine::new();
    m.twice(|t| {
        for offset in [1, 101, 201, 301] {
            let path = m.project().join("big.rs");
            t.tool(
                "Read",
                json!({"file_path": path, "offset": offset, "limit": 100}),
                1,
                &output(3000),
                false,
            );
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::ReRead).is_empty());
}

// ── big output ───────────────────────────────────────────────────────────────

#[test]
fn a_result_over_10k_tokens_is_a_finding() {
    let m = Machine::new();
    m.write("CLAUDE.md", "# Shop\n");
    m.twice(|t| {
        t.bash(
            "cd load && BASE=x k6 run load/charges.js 2>&1 | tee log",
            5,
            &output(14_000),
        )
        .calls(1);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `k6 run`");
    assert_eq!(f.evidence[0].label, "14k tokens");
    assert_eq!(f.fix.target.as_deref(), Some("CLAUDE.md"));
    // 1,000 tokens stay for a summary. The new line is 28 tokens, sent with 2 calls.
    let line = 28.0 * (1.25 + 0.05);
    assert_eq!(
        f.saving.tokens,
        Some((2.0 * (13_000.0 * 1.25 - line)) as u64)
    );
}

#[test]
fn a_result_of_10k_tokens_is_not() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("k6 run a.js", 5, &output(10_000)).calls(1);
    });
    assert!(m.findings(RuleId::BigOutput).is_empty());
}

#[test]
fn showing_files_and_diffs_is_reading_not_noise() {
    let m = Machine::new();
    m.twice(|t| {
        for line in [
            "cd src && cat a.rs b.rs; git log --oneline -3",
            "sed -n 1,760p a.rs",
            "git diff main...HEAD -- src | head -500",
            "for f in a b; do echo $f; cat $f; done",
        ] {
            t.bash(line, 1, &output(12_000));
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::BigOutput).is_empty());
}

#[test]
fn a_noisy_command_after_a_file_is_named() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("cat a.txt; make e2e", 1, &output(12_000)).calls(1);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `make e2e`");
    // The file may have been the big part.
    assert!(f.possible.is_some());
}

#[test]
fn a_script_typed_inline_can_be_noisy() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("python3 - <<'EOF'\nprint(1)\nEOF", 1, &output(12_000))
            .calls(1);
    });
    let f = m.finding(RuleId::BigOutput);
    assert_eq!(f.title, "Shorten the output of `python3`");
    assert!(f.possible.is_none());
}

#[test]
fn a_big_web_page_or_mcp_result_gets_advice_that_fits() {
    let of = |tool: &str| {
        let m = Machine::new();
        m.twice(|t| {
            t.tool(tool, json!({}), 1, &output(12_000), false).calls(1);
        });
        m.finding(RuleId::BigOutput)
    };
    let web = of("WebFetch");
    assert!(web.fix.text.contains("page"), "{}", web.fix.text);
    assert!(!format!("{:?}", web.fix).contains("to a file"));
    // An MCP server can return text that is needed whole, such as instructions.
    assert!(of("mcp__docs__read_file").possible.is_some());
}

#[test]
fn an_output_the_model_never_saw_costs_nothing() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("k6 run a.js", 5, &output(20_000));
    });
    assert_eq!(m.finding(RuleId::BigOutput).saving.tokens, Some(0));
}

// ── retry loop ───────────────────────────────────────────────────────────────

#[test]
fn the_same_failure_three_times_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        for pid in 0..3 {
            t.fail(
                "cargo test --test api",
                20,
                &format!("running 3 tests\nerror: connection refused on :5432 (pid {pid})"),
            );
        }
        t.calls(1);
    });
    let f = m.finding(RuleId::RetryLoop);
    assert_eq!(f.title, "Fix what makes `cargo test` fail");
    assert!(
        f.why.contains("connection refused on :5432 (pid 0)"),
        "{}",
        f.why
    );
    assert_eq!(f.evidence[0].label, "failed 3×");
    assert_eq!(f.fix.kind, FixKind::Check);
    // The first failure was useful; the other two took 20 s each, in two sessions.
    assert_eq!(f.saving.ms, 80_000);
}

#[test]
fn two_failures_are_not_a_loop() {
    let m = Machine::new();
    m.twice(|t| {
        t.fail("cargo test", 1, "error: refused")
            .fail("cargo test", 1, "error: refused");
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn failing_between_edits_is_a_fix_being_tried() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..4 {
            t.fail("cargo test", 1, "error: assertion failed")
                .edit("a.rs");
        }
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn failing_between_edits_made_by_a_shell_command_is_a_fix_being_tried() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..4 {
            t.fail("cargo test", 1, "error: assertion failed")
                .bash_edit("sed -i s/a/b/ a.rs", "a.rs");
        }
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn a_command_the_harness_blocked_did_not_fail() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..3 {
            t.tool(
                "Bash",
                json!({"command": "git push"}),
                1,
                "This command requires approval: error-prone",
                true,
            );
        }
        t.calls(1);
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

#[test]
fn different_errors_and_refused_commands_are_not_a_loop() {
    let m = Machine::new();
    m.twice(|t| {
        t.fail("make", 1, "error: no rule")
            .fail("make", 1, "error: missing separator")
            .fail("make", 1, "fatal: disk full");
        for _ in 0..3 {
            t.tool(
                "Bash",
                json!({"command": "git push"}),
                1,
                "The user doesn't want to proceed with this tool use.",
                true,
            );
        }
        // Only an exit code: `grep` found nothing.
        for _ in 0..3 {
            t.fail("grep -r x src", 1, "");
        }
    });
    assert!(m.findings(RuleId::RetryLoop).is_empty());
}

// ── slow command ─────────────────────────────────────────────────────────────

#[test]
fn a_slow_command_run_three_times_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.bash("pnpm vitest run", 100, "ok")
            .bash("pnpm vitest run", 90, "ok")
            .bash("pnpm vitest run", 80, "ok");
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.title, "Run less with `pnpm vitest`");
    assert_eq!(f.evidence[0].label, "ran 3×, 90s each");
    // One full run, the longest, is still needed.
    assert_eq!(f.saving.ms, 2 * 170_000);
    assert!(f.possible.is_some());
}

#[test]
fn waiting_for_permission_is_not_run_time() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..3 {
            t.bash("make all", 100, "ok").waited(45);
        }
    });
    assert!(m.findings(RuleId::SlowCommand).is_empty());
}

#[test]
fn the_text_a_command_writes_is_not_a_command() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..3 {
            t.bash(
                "cd app && export X=1 <<'EOF'\nrm old.txt\nEOF\npnpm vitest run",
                100,
                "ok",
            );
        }
    });
    let f = m.finding(RuleId::SlowCommand);
    assert_eq!(f.title, "Run less with `pnpm vitest`");
}

#[test]
fn a_slow_command_is_named_after_the_part_that_works() {
    for line in [
        "cat notes.md; pnpm vitest run",
        "cargo fmt --all && pnpm vitest run",
        "python3 - <<'EOF'\nprint(1)\nEOF\npnpm vitest run 2>&1 | tail -3",
        "git add -A && sed -i s/a/b/ x && pnpm vitest run",
        "for i in 1 2 3; do pnpm vitest run; done",
        "D=$(cat path.txt); pnpm vitest run",
        "PATH=\"$(pwd)/bin:$PATH\" pnpm vitest run",
        "X=$(pwd)/bin pnpm vitest run",
        "OUT=$(pnpm vitest run 2>&1 | tail -5); echo $OUT",
        "OUT=\"$(pnpm vitest run)\"",
        "(cd app && pnpm vitest run) 2>&1 | tail -3",
        "date; [[ -f x ]] && unset CI; pnpm vitest run",
        "bash -lc 'cd app && pnpm vitest run'",
        "timeout -s KILL 600 pnpm vitest run",
        "sudo -u me pnpm vitest run",
        "sleep 10 && pnpm vitest run",
        "for i in 1 2 3; do pnpm vitest run; sleep 1; done",
        "cat > m.txt <<'EOF'\ndon't (stop\nEOF\npnpm vitest run",
    ] {
        let m = Machine::new();
        m.twice(|t| {
            for _ in 0..3 {
                t.bash(line, 100, "ok");
            }
        });
        let f = m.finding(RuleId::SlowCommand);
        assert_eq!(f.title, "Run less with `pnpm vitest`", "{line}");
    }
}

/// Each piece of shell in front of the command, alone and after each other piece: a list of whole
/// lines only covers the lines someone thought of.
#[test]
fn what_comes_before_a_slow_command_does_not_hide_it() {
    let before = [
        "cd app && ",
        "cat a.txt | head -3; ",
        "X=$(pwd)/bin ",
        "X=\"$(cat 'a b' | wc -l) $Y\" ",
        "timeout 60 ",
        "echo \"it's (1\" >> log 2>&1; ",
        "D=$(cd \"$(dirname x)\" && pwd); ",
        "cat > m.txt <<'EOF'\ndon't $(stop\nEOF\n",
        "# don't (stop\n",
        "[[ -f x ]] && ",
        "if true; then ",
        "(cd app; ls) && ",
    ];
    let mut lines = vec![];
    for a in before {
        lines.push(a.to_owned());
        for b in before {
            lines.push(format!("{a}{b}"));
        }
    }
    let m = Machine::new();
    m.twice(|t| {
        for line in &lines {
            t.bash(&format!("{line}pnpm vitest run"), 100, "ok");
        }
    });
    let titles: Vec<_> = m
        .findings(RuleId::SlowCommand)
        .into_iter()
        .map(|f| (f.title, f.evidence[0].label.clone()))
        .collect();
    let all = format!("ran {}×, 100s each", lines.len());
    assert_eq!(titles, [("Run less with `pnpm vitest`".to_owned(), all)]);
}

#[test]
fn waiting_for_another_job_is_not_a_slow_command() {
    for line in [
        "until grep -q done log; do sleep 5; done; cat log",
        "while pgrep -f 'cargo test'; do sleep 5; done; make report",
        "sleep 90; make report",
        "sleep 1.5m; make report",
        "for i in 1 2 3; do curl -s localhost && break; sleep 30; done",
        "gh run watch 123 --exit-status; gh run view 123",
        "cat a.txt; sed -n 1,5p b.txt",
    ] {
        let m = Machine::new();
        m.twice(|t| {
            for _ in 0..3 {
                t.bash(line, 100, "ok");
            }
        });
        assert!(m.findings(RuleId::SlowCommand).is_empty(), "{line}");
    }
}

#[test]
fn a_slow_commit_is_the_work_of_its_hooks() {
    let message = "git commit -m \"$(cat <<'EOF'\nfix: don't (stop\nEOF\n)\" && git log -1";
    for (line, command) in [
        ("git add -A && git commit -qm x && git log -1", "git commit"),
        (message, "git commit"),
        ("git -C app/web commit -qm x", "git commit"),
        ("git push -u origin x", "git push"),
    ] {
        let m = Machine::new();
        m.twice(|t| {
            for _ in 0..3 {
                t.bash(line, 100, "ok");
            }
        });
        let f = m.finding(RuleId::SlowCommand);
        assert_eq!(f.title, format!("Speed up the hooks of `{command}`"));
        assert_eq!(f.fix.kind, FixKind::Check);
        assert!(f.fix.diff.is_empty());
    }
}

#[test]
fn quick_background_or_abandoned_commands_are_fine() {
    let m = Machine::new();
    m.twice(|t| {
        for _ in 0..4 {
            t.bash("make lint", 59, "ok");
            t.tool(
                "Bash",
                json!({"command": "make serve", "run_in_background": true}),
                300,
                "started",
                false,
            );
            t.bash("make deploy", 3600, "ok");
        }
        t.bash("make all", 100, "ok").bash("make all", 100, "ok");
    });
    assert!(m.findings(RuleId::SlowCommand).is_empty());
}

// ── cache break ──────────────────────────────────────────────────────────────

fn text() -> serde_json::Value {
    json!([{"type": "text", "text": "ok"}])
}

#[test]
fn changing_the_model_mid_session_is_a_finding() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.wait(30)
            .model("claude-sonnet-5-6")
            .call_with((0, 10, 0, 51_000), text());
    });
    let f = m.finding(RuleId::CacheBreak);
    assert_eq!(f.title, "Choose the model before the first prompt");
    assert_eq!(f.fix.kind, FixKind::Habit);
    assert_eq!(f.evidence[0].label, "1×, 50k tokens written again");
    // Written (1.25) where a cache read (0.05) would have done.
    assert_eq!(f.saving.tokens, Some((2.0 * 50_000.0 * 1.2) as u64));
    assert!(f.possible.is_none());
}

#[test]
fn a_lost_cache_with_no_recorded_cause_is_only_possible() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.wait(30).call_with((0, 10, 10_000, 41_000), text());
    });
    let f = m.finding(RuleId::CacheBreak);
    assert!(f.possible.is_some());
    assert_eq!(f.evidence[0].label, "1×, 40k tokens written again");
}

#[test]
fn an_expired_cache_a_small_context_and_a_compaction_are_fine() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.wait(301).call_with((0, 10, 0, 51_000), text());
        t.record(json!({"type": "system", "subtype": "compact_boundary"}));
        t.wait(10).call_with((0, 10, 0, 19_000), text());
        t.wait(10).call_with((0, 10, 0, 19_500), text());
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

#[test]
fn a_cache_lost_after_a_usage_limit_is_fine() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 50_000), text());
        t.record(
            json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit",
            "message": {"id": "limit", "role": "assistant", "model": "<synthetic>",
                "content": [{"type": "text", "text": "You've hit your 5-hour limit"}]}}),
        );
        t.wait(30).call_with((0, 10, 10_000, 41_000), text());
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

#[test]
fn a_cache_expires_from_when_the_last_call_was_sent() {
    let m = Machine::new();
    m.twice(|t| {
        t.call_with((0, 10, 0, 1000), text());
        t.prompt("go on");
        // The answer took 20 s, then 290 s passed: 310 s since the cache was used.
        t.wait(20).call_with((0, 10, 1000, 50_000), text());
        t.wait(290).call_with((0, 10, 10_000, 41_000), text());
    });
    assert!(m.findings(RuleId::CacheBreak).is_empty());
}

// ── stale line ───────────────────────────────────────────────────────────────

#[test]
fn a_path_that_moved_is_corrected() {
    let m = Machine::new();
    m.write("modules/api_gateway/stage.tf", "");
    m.write(
        "CLAUDE.md",
        "# Infra\n\nStages: `modules/gateway/stage.tf`\nGone: [notes](docs/notes.md)\n",
    );
    m.twice(|t| {
        t.calls(3);
    });
    let f = m.finding(RuleId::StaleLine);
    assert_eq!(f.title, "Fix 2 paths in CLAUDE.md that do not exist");
    assert_eq!(
        f.fix.diff,
        [
            LineChange::Remove("Stages: `modules/gateway/stage.tf`".into()),
            LineChange::Add("Stages: `modules/api_gateway/stage.tf`".into()),
        ]
    );
    assert!(f.fix.text.contains("line 4 (docs/notes.md)"));
    assert_eq!(f.evidence.len(), 2);
}

#[test]
fn words_that_only_look_like_paths_are_left_alone() {
    let m = Machine::new();
    m.write("src/main.rs", "");
    m.write("docs/a.md", "");
    m.write(
        "CLAUDE.md",
        "Repo `tinesoft/aigrep`, type `text/html`, branch `feat/login`, `src/main.rs:12`,\n\
         `docs/<name>.md`, `src/*.rs`, `~/x/y.md`, `/etc/x.conf`, `dist/target/app.js`,\n\
         `npm run a/b.js`, [site](https://example.com/a/b.html), [a](docs/a.md#part).\n\
         ```\ndocs/example.md `src/none.rs`\n```\n",
    );
    m.twice(|t| {
        t.calls(1);
    });
    assert!(m.findings(RuleId::StaleLine).is_empty());
}

#[test]
fn agents_md_counts_for_claude_code_only_when_it_is_imported() {
    let m = Machine::new();
    m.write("AGENTS.md", "See `docs/gone.md`.\n");
    m.twice(|t| {
        t.calls(1);
    });
    assert!(m.findings(RuleId::StaleLine).is_empty());
    m.write("CLAUDE.md", "@AGENTS.md\n");
    assert_eq!(
        m.finding(RuleId::StaleLine).title,
        "Fix 1 path in AGENTS.md that does not exist"
    );
}

/// Two sessions that read a file again and again, and `n` in all, in a project with an AGENTS.md
/// of about `tokens` that Claude Code doesn't load.
fn unlinked(tokens: usize, n: usize) -> Machine {
    let m = Machine::new();
    m.write("src/app.rs", "");
    m.write("AGENTS.md", &format!("# Shop\n\n{}\n", output(tokens)));
    m.write("CLAUDE.md", "Be brief.\n");
    m.twice(|t| {
        for _ in 0..3 {
            t.read("src/app.rs", 5000);
        }
        t.calls(2);
    });
    for i in 2..n {
        m.session(&format!("more{i}")).calls(3).save(m.home.path());
    }
    m
}

#[test]
fn loading_agents_md_at_last_is_part_of_what_a_fix_costs() {
    let m = unlinked(1000, 2);
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.fix.edits.len(), 2, "the line, and the link to it");
    // Without the file, the same finding saves more by what the file costs.
    let small = unlinked(1, 2).finding(RuleId::ReRead);
    let more = f.fix.always_loaded - small.fix.always_loaded;
    assert!(more > 900);
    let lost = small.saving.tokens.unwrap() - f.saving.tokens.unwrap();
    // 5 calls in 2 sessions: written once, then read.
    let want = 2.0 * more as f64 * (1.25 + 4.0 * 0.05);
    assert!((lost as f64 - want).abs() < 2.0, "{lost} is not {want}");
}

#[test]
fn a_link_that_costs_more_than_the_fix_saves_is_not_proposed() {
    let m = unlinked(9000, 10);
    let f = m.finding(RuleId::ReRead);
    assert_eq!(f.fix.target.as_deref(), Some("CLAUDE.md"));
    assert_eq!(f.fix.edits.len(), 1, "{:#?}", f.fix.edits);
    assert!(f.fix.always_loaded < 100);
    assert!(f.saving.tokens.unwrap() > 0);
}
