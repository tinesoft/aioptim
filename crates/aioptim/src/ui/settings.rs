//! The settings, each with its values side by side.

use super::canvas::{clip, width, Canvas, Rect};
use crate::app::{App, Click, SETTINGS};

pub(super) fn draw(c: &mut Canvas, app: &App) {
    let p = c.p;
    let (cols, rows) = (c.cols(), c.rows());
    let b = Rect::new(3, 2, cols - 6, rows - 6);
    c.boxed(b, "Settings", true);
    let step = if rows >= 36 { 4 } else { 3 };
    let values = if cols >= 125 { 58 } else { 48 };
    for (i, setting) in SETTINGS.into_iter().enumerate() {
        let y = 5 + i as i32 * step;
        let on = i == app.setting;
        if on {
            c.selected(Rect::new(4, y, b.w - 2, 2), true);
        }
        let (label, about) = setting.label();
        let fg = if on { p.sel_fg } else { p.fg };
        c.text(7, y, label, fg, None, on);
        c.text(7, y + 1, about, p.dim, None, false);
        c.reg(4, y, values - 6, 2, Click::Setting(i));
        let (all, at) = app.choices(setting);
        if all.is_empty() {
            c.text(values + 1, y, "not available yet", p.faint, None, false);
        }
        let mut x = values;
        for (j, value) in all.iter().enumerate() {
            let text = format!(" {} ", clip(value, b.right() - x - 3));
            if j == at {
                c.text(x, y, &text, p.accent, Some(p.panel_alt), true);
            } else {
                c.text(x, y, &text, p.dim, None, false);
            }
            c.reg(x, y, width(&text), 1, Click::Choice(i, j));
            x += width(&text) + 1;
        }
    }
    let y = b.bottom() - 4;
    let file = app.env.config_dir().join("config.toml");
    let saved = format!("Saved in {}", app.env.tilde(&file));
    c.text(7, y, &clip(&saved, b.w - 8), p.dim, None, false);
    for (i, problem) in app.config.problems.iter().take(2).enumerate() {
        let text = clip(problem, b.w - 8);
        c.text(7, y + 1 + i as i32, &text, p.warn, None, false);
    }
}
