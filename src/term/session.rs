//! Terminal lifecycle guard: raw mode, alternate screen, hidden cursor and
//! panic-safe restoration. Owned by the terminal agent.

use std::io;

/// Guard that restores the terminal when dropped and exposes an idempotent
/// global restore for the panic hook.
pub struct TerminalGuard {
    _private: (),
}

impl TerminalGuard {
    /// Enter raw mode + alternate screen + hide cursor and install a panic
    /// hook that restores the terminal before printing the panic.
    pub fn enter() -> io::Result<Self> {
        todo!("terminal agent")
    }

    /// Restore the terminal (idempotent; safe to call from a panic hook).
    pub fn restore() {}
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        Self::restore();
    }
}
