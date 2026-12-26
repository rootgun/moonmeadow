//! Contract smoke tests written before the scene and terminal implementations.
//! The verifier agent owns this directory and expands these into the full suite.

use moonmeadow::config::Config;
use moonmeadow::scene::growth_coverage;
use moonmeadow::term::{DiffEncoder, frame_to_cells};
use moonmeadow::{Frame, Preset, SceneParams, render};

fn reference_at(t: f32) -> Frame {
    let params = SceneParams::default();
    render(t, 1337, &params)
}

#[test]
fn render_produces_a_lit_meadow_and_red_moons() {
    let frame = reference_at(8.0);
    assert_eq!((frame.width(), frame.height()), (160, 80));

    let mut green = 0usize;
    let mut red = 0usize;
    for p in frame.pixels() {
        if p.g > 40 && p.g > p.r.saturating_add(20) && p.g > p.b.saturating_add(20) {
            green += 1;
        }
        if p.r > 120 && p.g < 100 {
            red += 1;
        }
    }
    let total = frame.pixels().len();
    assert!(
        green * 100 / total >= 15,
        "expected a lush meadow, got {green}/{total} green pixels"
    );
    assert!(
        red >= 20,
        "expected two glowing red moons, got {red} red pixels"
    );
    assert!(
        frame.pixel(2, 2).luma() < 24,
        "top-left sky should stay near black"
    );
}

#[test]
fn render_is_deterministic_in_t_seed_and_params() {
    let a = reference_at(3.5);
    let b = reference_at(3.5);
    assert_eq!(a, b);

    let other_seed = render(3.5, 1338, &SceneParams::default());
    assert_ne!(a, other_seed);

    let other_time = reference_at(4.0);
    assert_ne!(a, other_time);

    let storm = render(8.0, 1337, &Preset::Tempest.params());
    let reference = reference_at(8.0);
    assert_ne!(reference, storm);
}

#[test]
fn render_respects_requested_dimensions() {
    let mut params = SceneParams {
        width: 33,
        height: 17,
        ..SceneParams::default()
    };
    let frame = render(8.0, 7, &params);
    assert_eq!((frame.width(), frame.height()), (33, 17));
    assert_eq!(frame.pixels().len(), 33 * 17);

    params.width = 0;
    let empty = render(8.0, 7, &params);
    assert!(empty.is_empty());
}

#[test]
fn growth_is_monotonic_and_reaches_maturity() {
    let params = SceneParams::default();
    assert!(growth_coverage(0.0, &params) <= 0.02);
    let mut prev = -1.0f32;
    for step in 0..=40 {
        let t = step as f32 * 0.25;
        let c = growth_coverage(t, &params);
        assert!(
            (0.0..=1.0).contains(&c),
            "coverage out of range at t={t}: {c}"
        );
        assert!(
            c + 1e-6 >= prev,
            "growth must not shrink at t={t}: {prev} -> {c}"
        );
        prev = c;
    }
    assert!(growth_coverage(8.0, &params) >= 0.98);

    let mut fast = params.clone();
    fast.growth_speed = 2.0;
    assert!(growth_coverage(3.5, &fast) > growth_coverage(3.5, &params));
}

#[test]
fn half_block_encoder_basics() {
    let mut frame = Frame::new(2, 2);
    frame.set_pixel(0, 0, moonmeadow::Rgb::new(255, 0, 0));
    frame.set_pixel(0, 1, moonmeadow::Rgb::new(0, 255, 0));
    frame.set_pixel(1, 0, moonmeadow::Rgb::new(9, 9, 9));
    frame.set_pixel(1, 1, moonmeadow::Rgb::new(9, 9, 9));
    let cells = frame_to_cells(&frame);
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].ch, '▀');
    assert_eq!(cells[1].ch, '█');

    let mut enc = DiffEncoder::new(2, 1);
    let first = enc.render(&frame);
    assert!(!first.is_empty());
    assert!(
        enc.render(&frame).is_empty(),
        "unchanged frame must emit nothing"
    );
}

#[test]
fn config_defaults_parse() {
    let cfg = Config::default();
    assert_eq!(cfg.fps, 60);
    assert_eq!(cfg.preset, "reference");
    let parsed = Config::from_toml("seed = 99\n").expect("defaults should parse");
    assert_eq!(parsed.seed, 99);
    assert_eq!(parsed.scene, SceneParams::default());
}
