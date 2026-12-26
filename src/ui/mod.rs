//! Cell-level overlays (settings, help, HUD). Owned by the terminal agent.
//!
//! Every overlay is a pure painter over a `cols × rows` cell grid: no terminal
//! I/O happens here, and every write is clipped so tiny viewports never panic.

pub mod help;
pub mod hud;
pub mod layout;
pub mod settings;
