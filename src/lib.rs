//! moonmeadow — procedural night-meadow animation for the terminal.
//!
//! The core is a pure, deterministic function: [`render`] turns
//! `(time, seed, params)` into an RGB [`Frame`]. Everything terminal related
//! (half-block encoding, diffing, input, overlays) lives outside the scene so
//! frames can be rendered headlessly and tested as plain images.

pub mod app;
pub mod config;
pub mod frame;
pub mod params;
pub mod scene;
pub mod term;
pub mod ui;

pub use frame::{Frame, Rgb};
pub use params::{Preset, SceneParams};

/// Render one deterministic frame of the night meadow at local time `t`
/// (seconds) for `seed` and `params`.
///
/// The returned frame is exactly `params.width × params.height` pixels
/// (dimensions capped at [`params::MAX_DIMENSION`]). The same inputs always
/// produce the same frame; the scene keeps no hidden state.
pub fn render(t: f32, seed: u64, params: &SceneParams) -> Frame {
    scene::render(t, seed, params)
}
