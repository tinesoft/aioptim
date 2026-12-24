//! The README's screenshots: the real terminal UI on a made-up home. Run by
//! `tools/scripts/screenshots.mjs`, which names the folder and turns the cells into images.

mod common;

use std::path::Path;

use common::transcript::output;
use common::tui::{Home, Tui};
use common::{write, Transcript};
use ratatui::style::{Color, Modifier};
use serde_json::{json, Value};

const SCHEMA: &str = "Stop re-reading db/schema.sql";
const CHECKOUT: &str = "Stop re-reading src/checkout/cart.ts";

fn titled(
    home: &Home,
    id: &str,
    project: &str,
    days: i64,
    title: &str,
    work: &dyn Fn(&mut Transcript),
) {
    home.session(id, project, days, |t| {
        t.record(json!({"type": "ai-title", "aiTitle": title}));
        work(t);
    });
}

/// Three projects of a made-up developer, with 30 days of sessions.
fn developer() -> Home {
    let home = Home::new();
    let api = "code/billing-api";
    home.write(
        &format!("{api}/CLAUDE.md"),
        "# Billing API\n\nRun `make dev` first.\nMigrations: `docs/migrations.md`.\n",
    );
    home.write(&format!("{api}/docs/database.md"), "# Database\n");
    home.write(&format!("{api}/Makefile"), "dev:\n\tdocker compose up -d\n");
    home.write(&format!("{api}/db/schema.sql"), "");
    let titles = [
        "retry with backoff",
        "invoice totals off by one cent",
        "add the refunds endpoint",
        "webhook signature check",
        "index the ledger table",
        "split the billing worker",
        "proration on plan change",
        "export invoices as CSV",
    ];
    for (i, title) in titles.iter().enumerate() {
        titled(
            &home,
            &format!("api-{i}"),
            api,
            1 + 3 * i as i64,
            title,
            &|t| {
                for _ in 0..3 + i % 3 {
                    t.read("db/schema.sql", 6_000).calls(2);
                }
                t.edit("src/ledger.py");
                if i % 2 == 0 {
                    for _ in 0..3 {
                        t.fail(
                            "pytest",
                            48,
                            "could not connect to server: port 5432 refused",
                        );
                    }
                }
                for _ in 0..if i < 3 { 3 } else { 1 } {
                    t.bash("make test", 95, "214 passed").calls(2);
                }
                t.calls(8);
            },
        );
    }

    let shop = "code/web-shop";
    home.write(&format!("{shop}/CLAUDE.md"), "# Web shop\n");
    home.write(&format!("{shop}/src/checkout/cart.ts"), "");
    let before = |t: &mut Transcript| {
        for _ in 0..4 {
            t.read("src/checkout/cart.ts", 4_000).calls(1);
        }
        t.edit("src/checkout/cart.ts").calls(6);
    };
    for i in 0..8 {
        let days = 16 + i;
        titled(
            &home,
            &format!("old-{i}"),
            shop,
            days,
            "gift cards at checkout",
            &before,
        );
    }
    home.apply(CHECKOUT, 15);
    let titles = [
        "empty cart message",
        "keep the cart after sign-in",
        "shipping cost by country",
        "size guide on product pages",
    ];
    for i in 0..13 {
        let title = titles[i % titles.len()];
        titled(
            &home,
            &format!("new-{i}"),
            shop,
            1 + i as i64,
            title,
            &|t| {
                if i == 5 {
                    before(t);
                }
                t.read("src/checkout/cart.ts", 4_000)
                    .edit("src/checkout/cart.ts");
                if i % 4 == 0 {
                    t.bash("npm run build", 40, &output(16_000));
                }
                t.calls(9);
            },
        );
    }

    for i in 0..3 {
        titled(
            &home,
            &format!("app-{i}"),
            "code/mobile-app",
            2 + 5 * i,
            "dark mode",
            &|t| {
                t.read("lib/theme.dart", 3_000).edit("lib/theme.dart");
                t.bash("flutter test", 70, "ok").calls(10);
            },
        );
    }
    home
}

fn hex(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        // The app asks for truecolor, so a named colour is one the theme forgot.
        other => panic!("{other} is not a truecolor"),
    }
}

/// Every cell as `[symbol, text colour, background, bold]`, row by row.
fn cells(t: &Tui) -> Value {
    let b = t.buffer();
    let cell = |x, y| {
        let c = &b[(x, y)];
        let bold = c.modifier.contains(Modifier::BOLD);
        json!([c.symbol(), hex(c.fg), hex(c.bg), bold])
    };
    let row = |y| (0..b.area.width).map(|x| cell(x, y)).collect::<Vec<_>>();
    (0..b.area.height).map(row).collect::<Vec<_>>().into()
}

#[test]
#[ignore = "writes files: run tools/scripts/screenshots.mjs"]
fn screenshots() {
    let dir = std::env::var("AIOPTIM_SCREENSHOTS").expect("the folder to write to");
    let home = developer();
    for theme in ["dark", "light"] {
        home.config(&format!("theme = \"{theme}\"\n"));
        let shoot = |name: &str, t: &Tui| {
            let file = Path::new(&dir).join(format!("{name}-{theme}.json"));
            write(&file, &cells(t).to_string());
        };
        let mut t = Tui::open(&home);
        t.expect(&["billing-api", "web-shop", "mobile-app", SCHEMA]);
        shoot("fixes", &t);
        t.press("a");
        t.settle();
        shoot("apply", &t);
        t.press("esc");
        t.press("enter");
        t.expect(&["add the refunds endpoint"]);
        shoot("finding", &t);
        t.press("esc");
        t.press("4");
        t.expect(&[CHECKOUT]);
        shoot("before-after", &t);
    }
}
