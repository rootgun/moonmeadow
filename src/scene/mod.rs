//! Procedural night-meadow scene.
//!
//! This module is pure: it only touches its arguments and returns a [`Frame`].
//! No terminal I/O, no clock, no randomness beyond the deterministic PRNG
//! seeded from `seed`.

use crate::frame::Frame;
use crate::params::SceneParams;

/// Render the scene at local time `t` seconds.
///
/// CONTRACT: exact `params.width × params.height` (capped at
/// `MAX_DIMENSION`); deterministic in `(t, seed, params)`; empty frame for
/// zero dimensions.
pub fn render(_t: f32, _seed: u64, params: &SceneParams) -> Frame {
    let p = params.normalized();
    Frame::new(p.width, p.height)
}

/// Mean grass growth factor at time `t`: `0.0` at `t = 0`, monotonically
/// non-decreasing, `1.0` once the meadow has matured (≈ 6 s / growth_speed).
pub fn growth_coverage(_t: f32, _params: &SceneParams) -> f32 {
    0.0
}
