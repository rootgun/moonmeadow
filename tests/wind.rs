//! Independent wind-direction semantics check.
//!
//! The scene's wind model is one-directional: the default positive bias combs
//! the whole meadow to the right, while a negative bias reverses the flow to
//! the left. This test measures that from rendered RGB frames only, with the
//! travelling light pool switched off so the illumination is uniform and
//! cannot skew the horizontal brightness centroid.

use moonmeadow::{Frame, SceneParams, render};

/// Normalised x centroid of green luminance in the lower part of the meadow.
fn green_centroid_x(frame: &Frame) -> f64 {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    let y_start = (h * 72) / 100; // bottom 28% of the frame: dense blades/roots
    let mut total = 0.0f64;
    let mut weighted = 0.0f64;
    for y in y_start..h {
        for x in 0..w {
            let p = frame.pixel(x as u32, y as u32);
            // Subtract a small floor so background/ground haze does not count.
            let weight = p.g.saturating_sub(8) as f64;
            if weight > 0.0 {
                total += weight;
                weighted += weight * (x as f64 + 0.5) / w as f64;
            }
        }
    }
    assert!(total > 0.0, "meadow region has no green energy");
    weighted / total
}

fn wind_params(bias: f32) -> SceneParams {
    SceneParams {
        width: 160,
        height: 90,
        wind_bias: bias,
        light_pool: 0.0, // uniform illumination so centroid reflects geometry only
        ..SceneParams::default()
    }
}

#[test]
fn wind_bias_leans_the_mature_meadow_in_its_direction() {
    // Positive bias (including the +1.0 extreme and the 0.3 default) must put
    // the lit-blade centroid right of centre; negative bias puts it left.
    for seed in [0u64, 1, 2, 3, 4, 42, 1337] {
        let right = render(8.0, seed, &wind_params(1.0));
        let left = render(8.0, seed, &wind_params(-1.0));
        let right_c = green_centroid_x(&right);
        let left_c = green_centroid_x(&left);
        assert!(
            right_c > 0.503,
            "seed {seed}: wind_bias=+1.0 should comb the meadow right of centre, centroid {right_c:.4}"
        );
        assert!(
            left_c < 0.497,
            "seed {seed}: wind_bias=-1.0 should comb the meadow left of centre, centroid {left_c:.4}"
        );
        assert!(
            right_c - left_c > 0.015,
            "seed {seed}: wind directions should separate clearly, right={right_c:.4} left={left_c:.4}"
        );
    }

    // Default parameters use wind_bias = +0.3 and must still lean right; a
    // clearly negative bias must lean left.
    let default_c = green_centroid_x(&render(8.0, 1337, &wind_params(0.3)));
    let negative_c = green_centroid_x(&render(8.0, 1337, &wind_params(-0.9)));
    assert!(
        default_c > 0.503,
        "default wind_bias=+0.3 should comb right of centre, centroid {default_c:.4}"
    );
    assert!(
        negative_c < 0.497,
        "negative wind_bias=-0.9 should comb left of centre, centroid {negative_c:.4}"
    );
    assert!(
        default_c - negative_c > 0.015,
        "default vs negative bias should separate clearly: default={default_c:.4} negative={negative_c:.4}"
    );
}
