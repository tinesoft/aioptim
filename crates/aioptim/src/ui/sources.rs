//! What each harness lets us see.

use aioptim_core::{HarnessId, SourceReport, Tier};

use super::canvas::{clip, Canvas, Rect};
use crate::app::{App, Click};
use crate::text::plural;

/// What the sessions of a harness record.
fn records(h: HarnessId) -> &'static str {
    use HarnessId::*;
    match h {
        Cla | Cdx | Opc => "tokens · cache · errors · timing",
        Kil | Qwn | Gse | Cln => "tokens · errors",
        Fdr | Zed => "tokens per session · errors",
        Cnt => "tokens (CLI only) · no message times",
        Cur => "tokens (older editors only) · errors",
        Cpv => "tokens · timing · exit codes",
        Cpc => "tokens · cache · errors · timing",
        Grk => "tokens per turn · errors · timing",
        Vib => "tokens per session · errors · tool timing",
        Kir => "tool calls · errors",
        Agy => "tokens · cache · errors · timing",
        Dvn => "tokens · cache · timing · no exit codes",
        Aid => "tokens (rounded) · edits · no message times",
    }
}

fn count(s: &SourceReport) -> String {
    if s.sessions > 0 {
        s.sessions.to_string()
    } else if !s.supported {
        "not read yet".to_owned()
    } else if s.stores.is_empty() {
        "not found".to_owned()
    } else {
        "0".to_owned()
    }
}

pub(super) fn draw(c: &mut Canvas, app: &App) {
    let p = c.p;
    let b = Rect::new(3, 2, c.cols() - 6, c.rows() - 6);
    c.boxed(b, "Sources · what each harness lets us see", true);
    let alt = Some(p.panel_alt);
    c.fill(Rect::new(4, 3, b.w - 2, 1), p.panel_alt);
    let heads = [
        (13, "harness"),
        (34, "depth"),
        (66, "what its sessions record"),
    ];
    for (x, label) in heads {
        c.text(x, 3, label, p.dim, alt, false);
    }
    c.rt(60, 3, "sessions", p.dim, alt, false);
    let room = (b.bottom() - 5).max(1) as usize;
    let top = (app.harness + 1).saturating_sub(room);
    for (i, s) in app.sources.iter().enumerate().skip(top).take(room) {
        let y = 5 + (i - top) as i32;
        let on = i == app.harness;
        if on {
            c.selected(Rect::new(4, y, b.w - 2, 1), true);
        }
        c.chip(6, y, s.harness);
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(13, y, s.name, fg, None, on);
        let (glyph, fg) = p.tier(s.tier);
        let depth = format!("{glyph} {}", s.tier.name());
        c.text(34, y, &depth, fg, None, false);
        let fg = if s.sessions > 0 { p.fg } else { p.faint };
        c.rt(60, y, &count(s), fg, None, false);
        // A harness that changed its format warns here, and never breaks a scan.
        let (text, fg) = match s.problems.first() {
            Some(first) => {
                let files = plural(s.problems.len() as u32, "file");
                (format!("! {files} with a problem: {first}"), p.warn)
            }
            None => (records(s.harness).to_owned(), p.dim),
        };
        c.text(66, y, &clip(&text, b.right() - 68), fg, None, false);
        c.reg(4, y, b.w - 2, 1, Click::Harness(i));
    }
    if c.rows() < 40 {
        return; // no room for the legend
    }
    let legend = [
        (Tier::Full, "Every finding, with token and time savings."),
        (
            Tier::Tokens,
            "Every finding the data allows. Savings in tokens, with gaps shown as —.",
        ),
        (
            Tier::Behaviour,
            "Wandering, steering and correction findings only. No token savings.",
        ),
    ];
    for (i, (tier, text)) in legend.into_iter().enumerate() {
        let y = 26 + i as i32 * 2;
        let (glyph, fg) = p.tier(tier);
        let depth = format!("{glyph} {}", tier.name());
        c.text(6, y, &depth, fg, None, true);
        c.text(20, y, text, p.dim, None, false);
    }
    let note = "Session stores are read, never written. Databases are read from a copy.";
    c.text(6, 33, note, p.dim, None, false);
}
