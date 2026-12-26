//! Terminal lifecycle guard: raw mode, alternate screen, hidden cursor and
//! panic-safe restoration. Owned by the terminal agent.

use std::io::{self, Write};
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

/// True while the terminal is in our raw/alternate-screen session.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The panic hook is installed once and chains to the previous hook.
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Enter sequence: alternate screen, hide cursor, clear screen, home cursor,
/// set the window title.
const ENTER_SEQ: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H\x1b]0;moonmeadow\x07";

/// Restore sequence: reset SGR, leave synchronized-update mode, show cursor,
/// leave the alternate screen.
const RESTORE_SEQ: &[u8] = b"\x1b[0m\x1b[?2026l\x1b[?25h\x1b[?1049l";

/// Guard that restores the terminal when dropped and exposes an idempotent
/// global restore for the panic hook.
pub struct TerminalGuard {
    _private: (),
}

impl TerminalGuard {
    /// Enter raw mode + alternate screen + hide cursor and install a panic
    /// hook that restores the terminal before printing the panic.
    pub fn enter() -> io::Result<Self> {
        // Defensive: if a guard was somehow leaked, clean up first.
        if ACTIVE.load(Ordering::SeqCst) {
            Self::restore();
        }

        enable_raw_mode()?;
        ACTIVE.store(true, Ordering::SeqCst);

        let setup = (|| -> io::Result<()> {
            let mut out = io::stdout().lock();
            out.write_all(ENTER_SEQ)?;
            out.flush()
        })();
        if let Err(err) = setup {
            // Restore whatever was enabled before reporting the failure.
            Self::restore();
            return Err(err);
        }

        Self::install_panic_hook();
        Ok(Self { _private: () })
    }

    /// Restore the terminal (idempotent; safe to call from a panic hook).
    pub fn restore() {
        if !ACTIVE.swap(false, Ordering::SeqCst) {
            return;
        }
        // No panics or unwraps here: this runs from panic hooks and Drop.
        // I/O errors are intentionally ignored.
        {
            let stdout = io::stdout();
            let mut out = stdout.lock();
            let _ = out.write_all(RESTORE_SEQ);
            let _ = out.flush();
        }
        let _ = disable_raw_mode();
    }

    fn install_panic_hook() {
        if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
            return;
        }
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            Self::restore();
            previous(info);
        }));
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        Self::restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_is_a_harmless_noop_when_inactive() {
        assert!(!ACTIVE.load(Ordering::SeqCst));
        TerminalGuard::restore();
        TerminalGuard::restore();
        assert!(!ACTIVE.load(Ordering::SeqCst));
    }

    #[test]
    fn enter_sequence_takes_over_screen_and_hides_cursor() {
        let s = std::str::from_utf8(ENTER_SEQ).unwrap();
        assert!(s.contains("\x1b[?1049h"));
        assert!(s.contains("\x1b[?25l"));
        assert!(s.contains("\x1b[2J"));
        assert!(s.contains("\x1b]0;moonmeadow\x07"));
    }

    #[test]
    fn restore_sequence_order_leaves_the_shell_clean() {
        let s = std::str::from_utf8(RESTORE_SEQ).unwrap();
        let reset = s.find("\x1b[0m").unwrap();
        let sync = s.find("\x1b[?2026l").unwrap();
        let show = s.find("\x1b[?25h").unwrap();
        let alt = s.find("\x1b[?1049l").unwrap();
        assert!(reset < sync, "SGR reset precedes leaving sync mode");
        assert!(sync < show, "sync mode ends before showing the cursor");
        assert!(show < alt, "cursor is shown before leaving alt screen");
    }
}
