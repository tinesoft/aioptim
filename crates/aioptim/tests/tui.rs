//! The terminal UI: every screen in both themes, and what the keys and the mouse do. The app runs
//! on a fake home and draws on ratatui's test terminal.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;

use aioptim::app::Control;
use common::tui::{re_read, Home, Tui, RE_READ};
use ratatui::crossterm::event::MouseEventKind;
use ratatui::style::Color;

/// `name` in both themes, with the same app: `t` changes the theme everywhere.
fn both_themes(name: &str, t: &mut Tui) {
    insta::assert_snapshot!(format!("{name}_dark"), t.snapshot());
    t.press("t");
    insta::assert_snapshot!(format!("{name}_light"), t.snapshot());
    t.press("t");
}

/// Screens whose keys are their own: the theme comes from the settings.
fn both_modes(name: &str, home: &Home, show: impl Fn(&mut Tui)) {
    for theme in ["dark", "light"] {
        home.config(&format!("theme = \"{theme}\"\n"));
        let mut t = Tui::open(home);
        show(&mut t);
        insta::assert_snapshot!(format!("{name}_{theme}"), t.snapshot());
    }
}

#[test]
fn main_screens_look_like_the_design() {
    let home = Home::busy();
    home.apply(RE_READ, 2);
    let mut t = Tui::open(&home);
    both_themes("fixes", &mut t);
    t.press("2");
    both_themes("spend", &mut t);
    t.press("3");
    both_themes("sessions", &mut t);
    t.press("s");
    both_themes("settings", &mut t);
    t.press("S");
    both_themes("sources", &mut t);
}

#[test]
fn a_finding_and_its_fix_look_like_the_design() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("enter");
    both_themes("finding", &mut t);
}

#[test]
fn before_and_after_looks_like_the_design() {
    let mut t = Tui::open(&Home::failed_fix());
    t.press("4");
    both_themes("results", &mut t);
}

#[test]
fn the_first_scan_looks_like_the_design() {
    for theme in ["dark", "light"] {
        let home = Home::re_reading();
        home.config(&format!("theme = \"{theme}\"\n"));
        let t = Tui::opening(&home);
        insta::assert_snapshot!(format!("first_scan_{theme}"), t.snapshot());
    }
}

#[test]
fn modals_look_like_the_design() {
    let home = Home::re_reading();
    both_modes("help", &home, |t| {
        t.press("?");
    });
    // A retro is only listed when a harness can run it.
    home.write("bin/claude", "");
    let bin = home.path("bin").display().to_string();
    let home = home.var("PATH", &bin);
    both_modes("commands", &home, |t| {
        t.press(":");
    });
    both_modes("quit", &home, |t| {
        t.press("q");
    });
    both_modes("prices", &home, |t| {
        t.press("s");
        t.click("update now…");
    });
    both_modes("apply", &home, |t| {
        t.press("a");
        t.settle();
    });
    home.apply(RE_READ, 0);
    both_modes("undo", &home, |t| {
        t.press("u");
        t.settle();
    });
}

#[test]
fn the_first_scan_can_be_skipped_and_every_screen_used_meanwhile() {
    let home = Home::busy();
    let mut t = Tui::opening(&home);
    t.expect(&["Nothing leaves this machine", "Find sessions", "esc"]);
    t.press("esc");
    t.expect(&["┤ Projects ├", "Working out what to change…"]);
    for (key, title) in [
        ("2", "Weighted tokens a day"),
        ("3", "Sessions with the most"),
        ("4", "Applied fixes"),
        ("S", "Sources"),
        ("s", "Look back"),
        ("1", "┤ Projects ├"),
    ] {
        t.press(key);
        t.expect(&[title]);
    }
    t.settle();
    t.expect(&["9 sessions · 3 projects", RE_READ]);
}

#[test]
fn the_first_scan_gives_way_to_the_fixes_by_itself() {
    let home = Home::re_reading();
    let mut t = Tui::opening(&home);
    t.expect(&["Nothing leaves this machine"]);
    t.settle();
    t.expect(&["┤ Fixes for shop ├", RE_READ]);
}

#[test]
fn a_later_start_shows_the_fixes_at_once_and_picks_up_new_sessions() {
    let home = Home::re_reading().scanned();
    for id in ["n1", "n2"] {
        home.session(id, "code/new", 1, re_read);
    }
    let mut t = Tui::opening(&home);
    t.expect(&["┤ Projects ├"]);
    t.expect_not(&["Nothing leaves this machine"]);
    t.settle();
    t.expect(&["4 sessions · 2 projects", "new", "shop"]);
}

#[test]
fn an_empty_machine_says_what_to_do_next() {
    let mut t = Tui::open(&Home::new());
    t.expect(&["No sessions in 30 days", "No sessions to look at."]);
    // Nothing to act on, and nothing breaks.
    for keys in [
        "a", "c", "i", "u", "enter", "nN", "jk", "3", "enter", "4", "u", "enter", "2",
    ] {
        t.press(keys);
    }
    t.expect(&["No tokens recorded."]);
}

#[test]
fn savings_that_are_not_known_show_a_dash() {
    let mut t = Tui::open(&Home::busy());
    t.click("site");
    let (_, y) = t.at("re-reading src/index.ts");
    let screen = t.screen();
    let row = screen.lines().nth(y.into()).unwrap();
    assert!(row.contains('—'), "{row}");
    t.expect(&["no tokens"]);
    t.press("tab");
    t.press("enter");
    t.expect(&["no token estimate"]);
    t.press("2");
    t.expect(&["no token data"]);
    t.press("3");
    t.click("please do site-1");
    t.expect(&["— turns"]);
}

#[test]
fn dollars_show_only_at_api_prices() {
    let home = Home::busy();
    let mut t = Tui::open(&home);
    t.press("2");
    t.expect(&["At API prices", " $"]);
    t.press("$");
    t.expect(&[
        "dollars hidden · $ shows them",
        "Dollars hidden",
        "dollars off",
    ]);
    t.expect_not(&["$0", "$1", "$2", "$3"]);

    home.config("subscriptions = \"all\"\n");
    let mut t = Tui::open(&home);
    for keys in ["1", "enter", "2", "3", "4"] {
        t.press(keys);
        t.expect_not(&["$0", "$1", "$2", "$3"]);
    }
}

#[test]
fn keys_move_filter_and_sort() {
    let mut t = Tui::open(&Home::busy());
    t.expect(&["Fixes for shop", "sorted by impact"]);
    t.press("o");
    t.expect(&["sorted by tokens"]);
    t.press("ooo");
    t.expect(&["sorted by impact"]);
    t.press("fff");
    t.expect(&["Fix 2 paths in CLAUDE.md"]);
    t.expect_not(&[RE_READ]);
    t.press("f");
    t.expect(&["No corrections findings here"]);
    t.press("f");
    t.press("tab");
    t.press("down");
    t.expect(&["Fixes for api"]);
    t.press("jjj");
    t.expect(&["Fixes for your global setup", "~/.claude/CLAUDE.md"]);
}

#[test]
fn next_and_previous_go_around_the_findings_of_the_project() {
    let mut t = Tui::open(&Home::busy());
    t.press("enter");
    let first = t.screen();
    t.press("n");
    assert_ne!(t.screen(), first);
    t.press("N");
    assert_eq!(t.screen(), first);
    t.press("esc");
    t.expect(&["┤ Projects ├"]);
}

#[test]
fn a_session_opens_its_top_fix() {
    let mut t = Tui::open(&Home::busy());
    t.press("3");
    t.expect(&["please do shop-1", "failed 33%"]);
    t.press("down");
    t.press("enter");
    t.expect(&["┤ Evidence ├", RE_READ]);
}

#[test]
fn everything_can_be_clicked() {
    let mut t = Tui::open(&Home::busy());
    t.click("api");
    t.expect(&["Fixes for api"]);
    t.click("shop");
    t.click("§ steering");
    t.expect_not(&[RE_READ]);
    t.click(" all ");
    t.click("Fix 2 paths");
    t.expect(&["┤ Projects ├"]);
    t.click("Fix 2 paths");
    t.expect(&["┤ Evidence ├"]);
    t.click("esc back");
    t.click("4 Before/after");
    t.expect(&["┤ Applied fixes ├"]);
    t.click("2 Spend");
    t.expect(&["┤ By project ├"]);
    t.click("3 Sessions");
    t.click("please do shop-2");
    t.expect(&["┤ please do shop-2"]);
    t.click("? help");
    t.expect(&["┤ Keys ├"]);
    // Outside the modal.
    t.mouse(down(), 1, 10);
    t.expect_not(&["┤ Keys ├"]);
    t.click("s settings");
    t.click("7 days");
    t.settle();
    t.expect(&["last 7 days"]);
}

fn down() -> MouseEventKind {
    MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left)
}

#[test]
fn the_wheel_moves_the_selection() {
    let mut t = Tui::open(&Home::busy());
    let before = t.at("┤ Why, and the fix ├");
    t.mouse(MouseEventKind::ScrollDown, 60, 12);
    let mut keys = Tui::open(&Home::busy());
    keys.press("down");
    assert_eq!(t.screen(), keys.screen());
    assert_eq!(t.at("┤ Why, and the fix ├"), before);
}

#[test]
fn the_command_palette_finds_and_runs_commands() {
    let mut t = Tui::open(&Home::busy());
    t.press(":");
    t.expect(&["┤ Command palette ├", "type to filter…", "enter run"]);
    // Letters that move elsewhere are typed here.
    t.press("jk");
    t.expect(&["› jk", "0 commands", "no command matches"]);
    t.press("enter");
    t.expect(&["┤ Command palette ├"]);
    t.press("backspace");
    t.press("backspace");
    t.press("REPORT");
    t.expect(&["1 command ", "Export a report"]);
    t.press("enter");
    t.expect(&["┤ Export a report ├"]);
    t.press("esc");

    t.press(":");
    t.expect(&["type to filter…"]);
    t.press("down");
    t.press("enter");
    t.expect(&["Weighted tokens a day"]);

    t.click(": commands");
    t.click("Update the prices");
    t.expect(&["┤ Update the prices? ├"]);
    t.press("esc");
    t.expect(&["Look back"]);

    for close in [":", "`", "esc"] {
        t.press("`");
        t.expect(&["┤ Command palette ├"]);
        t.press(close);
        t.expect_not(&["┤ Command palette ├"]);
    }
}

#[test]
fn the_command_palette_lists_what_works_in_the_view() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press(":");
    t.expect(&["Apply the selected fix", "Change the sort order"]);
    t.click("Open the selected finding");
    t.expect(&["┤ Evidence ├"]);
    t.press(":");
    t.expect(&["Next finding"]);
    t.expect_not(&["Open the selected finding", "Change the sort order"]);
    t.press("esc");
    t.press("4:");
    t.expect_not(&["selected f", "Next finding"]);

    home.apply(RE_READ, 0);
    let mut t = Tui::open(&home);
    t.press(":");
    t.expect(&["Undo the selected fix"]);
    t.expect_not(&["Apply the selected fix"]);
    t.press("esc");
    t.press("4:");
    t.expect(&["Undo the selected fix"]);
}

#[test]
fn the_command_picked_stays_when_the_findings_load() {
    let home = Home::re_reading().scanned();
    let mut t = Tui::opening(&home);
    t.press(":");
    t.expect_not(&["Apply the selected fix", "Export a report"]);
    for _ in 0..12 {
        t.press("down");
    }
    t.settle();
    t.expect(&["Apply the selected fix", "Export a report"]);
    t.press("enter");
    t.expect(&["┤ Keys ├"]);
}

#[test]
fn every_command_fits_the_smallest_terminal() {
    let mut t = Tui::sized(&Home::busy(), 100, 30);
    t.settle();
    t.press(":");
    t.expect(&["Go to Fixes", "Quit  ", "╯"]);
    t.click("Quit  ");
    t.expect(&["Leave AI Optimizer?"]);
}

#[test]
fn three_accents_and_both_themes_are_kept() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    let mut seen = vec![];
    for accent in ["amber", "teal", "indigo", "amber"] {
        t.expect(&[accent]);
        seen.push(t.colour("▁▃▆"));
        t.press("A");
    }
    assert_eq!(seen[0], Color::Rgb(0xe6, 0xb5, 0x52));
    assert_eq!(seen[1], Color::Rgb(0x5f, 0xd6, 0xbf));
    assert_eq!(seen[2], Color::Rgb(0x93, 0xa4, 0xff));
    assert_eq!(seen[3], seen[0]);
    t.press("t");
    let t = Tui::open(&home);
    t.expect(&["teal"]);
    assert_eq!(t.colour("▁▃▆"), Color::Rgb(0x15, 0x7a, 0x6c));
}

#[test]
fn a_terminal_without_truecolor_gets_named_colours() {
    let mut t = Tui::with(&Home::busy(), 132, 40, false);
    t.settle();
    for theme in ["dark", "light"] {
        for keys in ["1", "?", "esc", "2", "3", "4", "s"] {
            t.press(keys);
            for cell in t.buffer().content() {
                let named = |c| !matches!(c, Color::Rgb(..));
                assert!(named(cell.fg) && named(cell.bg), "{theme}: {cell:?}");
            }
        }
        t.press("t");
    }
}

#[test]
fn settings_are_saved_as_they_are_picked() {
    let home = Home::re_reading();
    home.config("# mine\nmin_sessions = 2\n");
    let mut t = Tui::open(&home);
    t.press("s");
    t.press("right");
    t.press("down");
    t.press("right");
    t.settle();
    let config = home.read(".aioptim/config.toml");
    assert!(config.starts_with("# mine\n"), "{config}");
    assert!(config.contains("min_sessions = 3"), "{config}");
    let t = Tui::open(&home);
    t.expect(&["last 7 days"]);
    // Two sessions are no longer enough, unless it was very costly.
    t.expect_not(&["Fix 2 paths"]);
}

#[test]
fn it_opens_on_the_screen_picked_in_the_settings() {
    let home = Home::re_reading().scanned();
    home.config("open_on = \"spend\"\n");
    Tui::opening(&home).expect(&["┤ By project ├"]);
}

#[test]
fn a_config_file_that_cannot_be_read_is_left_alone() {
    let home = Home::re_reading();
    home.config("min_sessions = = 2\n");
    let mut t = Tui::open(&home);
    t.press("t");
    t.expect(&["not saved"]);
    assert_eq!(home.read(".aioptim/config.toml"), "min_sessions = = 2\n");
}

#[test]
fn an_ignored_finding_stays_away() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("i");
    t.expect(&["ignored", "Nothing left to fix here."]);
    Tui::open(&home).expect_not(&[RE_READ]);
}

#[test]
fn copy_gives_the_fix_or_the_task() {
    let mut t = Tui::open(&Home::re_reading());
    t.press("c");
    t.expect(&["fix copied"]);
    let text = t.app.take_copied().unwrap();
    assert!(text.starts_with("CLAUDE.md\n+ "), "{text}");
    assert!(text.contains("`src/app.rs`: search it"), "{text}");
    assert_eq!(t.app.take_copied(), None);

    let mut t = Tui::open(&Home::busy());
    t.click("Fix what makes `pytest` fail");
    t.press("c");
    t.expect(&["task copied"]);
    assert!(t.app.take_copied().unwrap().contains("pytest"));
}

#[test]
fn a_fix_is_written_only_after_its_diff_and_a_yes() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("a");
    t.settle();
    t.expect(&[
        "Apply this fix?",
        "`src/app.rs`: search it",
        "tokens a session",
    ]);
    t.press("esc");
    assert_eq!(home.read("code/shop/CLAUDE.md"), "# Shop\n");

    t.press("a");
    t.settle();
    t.press("enter");
    t.until("applied", |t| t.shows("applied to CLAUDE.md · u to undo"));
    t.settle();
    assert!(home.read("code/shop/CLAUDE.md").contains("`src/app.rs`"));
    t.expect(&["✓ done", "0 open findings", "1 fix applied", "u undo"]);
    t.press("4");
    t.expect(&[RE_READ, "… too early"]);

    t.press("u");
    t.settle();
    t.expect(&["Undo this fix?"]);
    t.press("enter");
    t.until("undone", |t| t.shows("undone"));
    t.settle();
    assert_eq!(home.read("code/shop/CLAUDE.md"), "# Shop\n");
    t.expect(&["No fix is applied yet."]);
}

#[test]
fn a_file_that_changed_meanwhile_is_shown_again_before_it_is_written() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("a");
    t.settle();
    home.write("code/shop/CLAUDE.md", "# Shop, renamed\n");
    t.press("enter");
    t.settle();
    t.expect(&["Apply this fix?", "Shop, renamed"]);
    assert_eq!(home.read("code/shop/CLAUDE.md"), "# Shop, renamed\n");
    t.press("enter");
    t.settle();
    let text = home.read("code/shop/CLAUDE.md");
    assert!(text.starts_with("# Shop, renamed\n") && text.contains("`src/app.rs`"));
}

#[test]
fn a_long_diff_scrolls() {
    let home = Home::re_reading();
    let mut lines = String::new();
    for n in 0..30 {
        lines.push_str(&format!("- See `src/moved{n}.rs`.\n"));
        home.write(&format!("code/shop/lib/moved{n}.rs"), "");
    }
    home.write("code/shop/CLAUDE.md", &lines);
    let mut t = Tui::open(&home);
    t.click("do not exist");
    t.press("a");
    t.settle();
    t.expect(&["− - See `src/moved0.rs`", "↑↓ lines 1–"]);
    t.press("jjjjjjjjjj");
    t.expect(&["↑↓ lines 11–"]);
    t.expect_not(&["moved0.rs"]);
}

#[test]
fn a_long_line_is_shown_whole_before_it_is_written() {
    let home = Home::re_reading();
    let words: String = (0..60).map(|n| format!("word{n} ")).collect();
    home.write("code/shop/lib/moved.rs", "");
    home.write(
        "code/shop/CLAUDE.md",
        &format!("See `src/moved.rs` {words}end.\n"),
    );
    let mut t = Tui::open(&home);
    t.click("does not exist");
    t.press("a");
    t.settle();
    t.expect(&["Apply this fix?", "end."]);
}

#[test]
fn a_fix_that_did_not_help_leads_to_a_stronger_one() {
    let mut t = Tui::open(&Home::failed_fix());
    t.press("4");
    t.expect(&["= no change", "opens the stronger fix"]);
    t.press("enter");
    t.expect(&["┤ Evidence ├", RE_READ, "did not help"]);
}

#[test]
fn a_task_is_offered_when_aioptim_cannot_write_the_fix() {
    let mut t = Tui::open(&Home::busy());
    t.click("Fix what makes `pytest` fail");
    t.press("enter");
    t.expect(&["c copy the task"]);
    t.expect_not(&["a apply"]);
    t.press("a");
    t.expect(&["can't write this one"]);
}

#[test]
fn a_habit_is_marked_as_done_and_can_be_taken_back() {
    let home = Home::new();
    for id in ["s1", "s2"] {
        home.session(id, "code/shop", 1, |t| {
            let text = serde_json::json!([{"type": "text", "text": "ok"}]);
            t.call_with((0, 10, 0, 50_000), text.clone());
            t.wait(301).prompt("and now?");
            t.wait(5).call_with((0, 10, 0, 51_000), text);
        });
    }
    let mut t = Tui::open(&home);
    t.expect(&["a habit, no file", "a mark done"]);
    t.press("enter");
    t.click("a mark as done");
    t.until("marked", |t| t.shows("marked as done"));
    t.settle();
    t.press("4");
    t.expect(&["… too early", "1 fix applied"]);
    t.press("u");
    t.settle();
    t.expect(&["Undo this fix?", "a habit"]);
    t.press("enter");
    t.settle();
    t.expect(&["No fix is applied yet."]);
}

#[test]
fn prices_are_downloaded_only_after_a_yes() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let url = format!("http://{}/api.json", server.local_addr().unwrap());
    let home = Home::re_reading().var("AIOPTIM_PRICES_URL", &url);
    let mut t = Tui::open(&home);
    t.press("s");
    t.click("update now…");
    t.expect(&["Update the prices?", &url]);
    t.press("esc");
    t.click("update now…");
    assert!(server.accept().is_err(), "asked before the yes");

    server.set_nonblocking(false).unwrap();
    let answer = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let body =
            r#"{"anthropic": {"models": {"claude-next": {"cost": {"input": 3, "output": 15}}}}}"#;
        let head = format!("Content-Length: {}\r\nConnection: close", body.len());
        write!(stream, "HTTP/1.1 200 OK\r\n{head}\r\n\r\n{body}").unwrap();
    });
    t.press("enter");
    t.until("saved", |t| t.shows("saved 1 model price"));
    answer.join().unwrap();
    let kept = home.read(".aioptim/prices.json");
    assert!(kept.contains("claude-next"), "{kept}");
}

#[test]
fn secrets_and_control_characters_never_reach_the_screen() {
    let home = Home::new();
    let secret = concat!("ghp_", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    for id in ["s1", "s2"] {
        home.session(id, "code/shop", 1, |t| {
            t.prompt(&format!("use {secret} \x1b[31mred"));
            for _ in 0..3 {
                t.fail("deploy", 5, &format!("bad token {secret} \x1b[2J"));
            }
        });
    }
    let mut t = Tui::open(&home);
    t.expect(&["deploy"]);
    for keys in ["1", "enter", "3", "4"] {
        t.press(keys);
        t.expect_not(&["A1b2C3", "\x1b"]);
    }
}

#[test]
fn other_sizes_fit_and_a_tiny_one_says_so() {
    let home = Home::busy();
    for (w, h) in [(100, 30), (110, 60), (220, 50)] {
        let mut t = Tui::sized(&home, w, h);
        t.press("esc");
        t.settle();
        for keys in [
            "1", "enter", "2", "3", "4", "S", "s", "?", "esc", "`", "esc",
        ] {
            t.press(keys);
        }
        t.press("1");
        t.expect(&["┤ Projects ├", RE_READ, "? help"]);
    }
    Tui::sized(&home, 80, 24).expect(&["too small", "100×30"]);
}

#[test]
fn quitting_asks_first() {
    let mut t = Tui::open(&Home::re_reading());
    assert_eq!(t.press("q"), Control::Continue);
    t.expect(&["Leave AI Optimizer?"]);
    t.press("esc");
    t.expect_not(&["Leave AI Optimizer?"]);
    t.press("q");
    assert_eq!(t.press("q"), Control::Quit);
}

#[test]
fn a_report_is_written_in_the_format_picked() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("x");
    t.expect(&[
        "Export a report",
        "aioptim report ~/code/shop --format html",
    ]);
    t.press("down");
    t.expect(&["--format md"]);
    t.click("JSON");
    t.expect(&["--format json"]);
    t.press("enter");
    t.expect(&["wrote aioptim-shop.json"]);
    assert!(home.read("aioptim-shop.json").contains(RE_READ));
}

#[test]
fn the_harness_that_runs_a_retro_is_a_setting() {
    let home = Home::re_reading();
    let mut t = Tui::open(&home);
    t.press("s");
    t.click("Codex CLI");
    assert!(home
        .read(".aioptim/config.toml")
        .contains("retro_with = \"cdx\""));
    t.click("ask each time");
    assert!(!home.read(".aioptim/config.toml").contains("retro_with"));
}
