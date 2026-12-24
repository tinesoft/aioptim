//! Copies text, ported from aigrep: through the system clipboard, or through the terminal
//! (OSC 52) over SSH and on Linux without a display, as in a container.

use std::cell::RefCell;
use std::io::{self, Write};

use aioptim_core::Env;

thread_local! {
    /// Kept for the whole run: on X11 the copied text lives only as long as its owner.
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

/// `out` is the terminal.
pub(crate) fn copy(env: &Env, text: &str, out: &mut impl Write) -> io::Result<()> {
    let has = |name| env.var(name).is_some();
    let linux = cfg!(target_os = "linux");
    let remote = has("SSH_CONNECTION") || has("SSH_TTY");
    let display = has("DISPLAY") || has("WAYLAND_DISPLAY");
    let through_terminal = remote || linux && !display || !system(text);
    // On Linux what arboard holds can vanish when aioptim exits, so send both.
    if through_terminal || linux {
        write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
        out.flush()?;
    }
    Ok(())
}

fn system(text: &str) -> bool {
    CLIPBOARD.with_borrow_mut(|clipboard| {
        if clipboard.is_none() {
            *clipboard = arboard::Clipboard::new().ok();
        }
        clipboard.as_mut().is_some_and(|c| c.set_text(text).is_ok())
    })
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let at = |i| u32::from(*chunk.get(i).unwrap_or(&0));
        let n = at(0) << 16 | at(1) << 8 | at(2);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
