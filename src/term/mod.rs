//! Terminal layer: half-block encoder, ANSI diff renderer and session
//! lifecycle. The implementation is owned by the terminal agent; the public
//! surface below is the contract used by the app and tests.

pub mod encoder;
pub mod session;

pub use encoder::{Cell, DiffEncoder, frame_to_cells, frame_to_cells_into};
pub use session::TerminalGuard;
