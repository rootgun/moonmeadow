//! Determinism, purity, dimension and parameter-sensitivity tests for `render`.

mod common;

use moonmeadow::params::MAX_DIMENSION;
use moonmeadow::{Frame, Preset, SceneParams, render};

fn params_sized(width: u32, height: u32) -> SceneParams {
    SceneParams {
        width,
        height,
        ..SceneParams::default()
    }
}

fn frame_diff_count(a: &Frame, b: &Frame) -> usize {
    if a.width() != b.width() || a.height() != b.height() {
        return a.pixel_count().max(b.pixel_count());
    }
    a.pixels()
        .iter()
        .zip(b.pixels())
        .filter(|(pa, pb)| pa != pb)
        .count()
}

fn assert_frames_equal(a: &Frame, b: &Frame, what: &str) {
    assert_eq!(
        (a.width(), a.height()),
        (b.width(), b.height()),
        "{what}: dimensions differ"
    );
    if a.pixels() != b.pixels() {
        let diffs = frame_diff_count(a, b);
        let first = a
            .pixels()
            .iter()
            .zip(b.pixels())
            .position(|(pa, pb)| pa != pb)
            .unwrap();
        panic!(
            "{what}: {}x{} frames differ at {diffs}/{} pixels (first mismatch at index {first}: {:?} vs {:?})",
            a.width(),
            a.height(),
            a.pixel_count(),
            a.pixels()[first],
            b.pixels()[first]
        );
    }
}

fn assert_frames_differ(a: &Frame, b: &Frame, what: &str) {
    if a.width() != b.width() || a.height() != b.height() {
        return;
    }
    if a.pixels() == b.pixels() {
        panic!(
            "{what}: expected frames to differ, but both {}x{} frames are pixel-identical",
            a.width(),
            a.height()
        );
    }
}

#[test]
fn render_is_repeatable_without_hidden_state() {
    let params = params_sized(96, 48);
    let first = render(8.0, 1337, &params);
    let second = render(8.0, 1337, &params);
    assert_frames_equal(&first, &second, "repeated render at t=8");

    // An unrelated render between calls must not perturb the result.
    let _ = render(2.3, 99, &Preset::Tempest.params());
    let _ = render(0.0, 0, &Preset::Bloom.params());
    let third = render(8.0, 1337, &params);
    assert_frames_equal(&first, &third, "render after unrelated calls");
}

#[test]
fn changing_seed_or_time_changes_the_mature_frame() {
    let params = params_sized(96, 48);
    let base = render(8.0, 1337, &params);
    for other_seed in [0u64, 1, 42, 1338, u64::MAX] {
        let other = render(8.0, other_seed, &params);
        assert_frames_differ(&base, &other, &format!("seed {other_seed} vs 1337"));
    }
    for other_time in [7.0f32, 8.25, 8.5, 9.0] {
        let other = render(other_time, 1337, &params);
        assert_frames_differ(&base, &other, &format!("time {other_time} vs 8.0"));
    }
}

#[test]
fn every_visual_parameter_changes_the_mature_frame() {
    let base_params = params_sized(120, 60);
    let base = render(8.0, 1337, &base_params);

    // Values are strong, in-range departures from the defaults, chosen so the
    // effect is not hidden by saturation or by growth still being in progress.
    type Modify = fn(&mut SceneParams);
    let cases: [(&str, Modify); 11] = [
        ("moon_size", |p| p.moon_size = 1.75),
        ("moon_glow", |p| p.moon_glow = 2.3),
        ("density", |p| p.density = 1.8),
        ("grass_height", |p| p.grass_height = 1.8),
        ("growth_speed", |p| p.growth_speed = 0.35),
        ("wind_sway", |p| p.wind_sway = 2.3),
        ("wind_speed", |p| p.wind_speed = 2.8),
        ("wind_bias", |p| p.wind_bias = -0.9),
        ("glow", |p| p.glow = 2.3),
        ("bloom", |p| p.bloom = 2.4),
        ("light_pool", |p| p.light_pool = 2.0),
    ];

    for (name, modify) in cases {
        let mut params = base_params.clone();
        modify(&mut params);
        params.normalize();
        let changed = render(8.0, 1337, &params);
        assert_frames_differ(
            &base,
            &changed,
            &format!("changing visual parameter `{name}`"),
        );
    }
}

#[test]
fn presets_produce_distinct_mature_frames() {
    let mut frames = Vec::new();
    for preset in Preset::ALL {
        let mut params = preset.params();
        params.width = 96;
        params.height = 48;
        frames.push((preset, render(8.0, 1337, &params)));
    }
    for i in 0..frames.len() {
        for j in (i + 1)..frames.len() {
            assert_frames_differ(
                &frames[i].1,
                &frames[j].1,
                &format!("preset {:?} vs {:?}", frames[i].0, frames[j].0),
            );
        }
    }
}

#[test]
fn render_matches_exact_requested_dimensions_including_odd_sizes() {
    let sizes = [
        (1u32, 1u32),
        (1, 2),
        (2, 1),
        (3, 3),
        (7, 5),
        (16, 9),
        (31, 17),
        (33, 16),
        (64, 32),
    ];
    for (w, h) in sizes {
        let params = params_sized(w, h);
        let frame = render(8.0, 1337, &params);
        assert_eq!(
            (frame.width(), frame.height()),
            (w, h),
            "requested {w}x{h} pixels"
        );
        assert_eq!(frame.pixels().len(), (w * h) as usize);
        assert_eq!(frame.pixel_count(), (w * h) as usize);
        assert!(!frame.is_empty(), "{w}x{h} frame should not be empty");
        assert_eq!(frame.row(0).len(), w as usize);
    }

    // Zero dimensions yield an empty frame while preserving the reported size.
    for (w, h) in [(0u32, 0u32), (0, 17), (23, 0)] {
        let params = params_sized(w, h);
        let frame = render(8.0, 1337, &params);
        assert_eq!(
            (frame.width(), frame.height()),
            (w, h),
            "zero-sized frame must preserve requested dimensions"
        );
        assert!(frame.is_empty(), "{w}x{h} frame must be empty");
        assert_eq!(frame.pixel_count(), 0);
        assert!(frame.pixels().is_empty());
    }
}

#[test]
fn render_caps_oversized_dimensions_at_max_dimension() {
    let mut wide = params_sized(MAX_DIMENSION + 123, 1);
    let frame = render(8.0, 1337, &wide);
    assert_eq!((frame.width(), frame.height()), (MAX_DIMENSION, 1));
    assert_eq!(frame.pixel_count(), MAX_DIMENSION as usize);

    let mut tall = params_sized(1, MAX_DIMENSION + 456);
    let frame = render(8.0, 1337, &tall);
    assert_eq!((frame.width(), frame.height()), (1, MAX_DIMENSION));
    assert_eq!(frame.pixel_count(), MAX_DIMENSION as usize);

    wide.width = u32::MAX;
    tall.height = u32::MAX;
    assert_eq!(render(8.0, 1337, &wide).width(), MAX_DIMENSION);
    assert_eq!(render(8.0, 1337, &tall).height(), MAX_DIMENSION);
}

#[test]
fn non_finite_and_out_of_range_params_match_normalized() {
    let garbage = SceneParams {
        width: u32::MAX,
        height: 13,
        moon_size: f32::NAN,
        moon_glow: f32::INFINITY,
        density: f32::NEG_INFINITY,
        grass_height: 1.0e38,
        growth_speed: -50.0,
        wind_sway: f32::NAN,
        wind_speed: f32::INFINITY,
        wind_bias: f32::NEG_INFINITY,
        glow: -10.0,
        bloom: f32::NAN,
        light_pool: 99.0,
    };

    let normalized = garbage.normalized();
    assert_eq!(normalized.width, MAX_DIMENSION);
    let expected = render(8.0, 1337, &normalized);
    let actual = render(8.0, 1337, &garbage);
    assert_frames_equal(
        &actual,
        &expected,
        "render with garbage params must equal render with params.normalized()",
    );
    assert_eq!((actual.width(), actual.height()), (MAX_DIMENSION, 13));

    // Mutating normalize() must give the same sanitized params, and render
    // must accept a second flavour of garbage without panicking.
    let mut garbage2 = SceneParams {
        width: 29,
        height: 9,
        moon_size: f32::NEG_INFINITY,
        moon_glow: -100.0,
        density: 0.0,
        grass_height: f32::INFINITY,
        growth_speed: f32::NAN,
        wind_sway: -5.0,
        wind_speed: f32::NAN,
        wind_bias: 100.0,
        glow: f32::NAN,
        bloom: -1.0,
        light_pool: f32::NEG_INFINITY,
    };
    let normalized2 = garbage2.normalized();
    garbage2.normalize();
    assert_eq!(garbage2, normalized2);
    let expected2 = render(1.25, 99, &normalized2);
    let actual2 = render(1.25, 99, &garbage2);
    assert_frames_equal(&actual2, &expected2, "second garbage parameter set");
}

#[derive(Clone, Copy)]
struct Job {
    seed: u64,
    preset: Preset,
    t: f32,
    width: u32,
    height: u32,
}

fn job_frame(job: Job) -> Frame {
    let mut params = job.preset.params();
    params.width = job.width;
    params.height = job.height;
    render(job.t, job.seed, &params)
}

#[test]
fn parallel_renders_agree_with_sequential_results() {
    let jobs = [
        Job {
            seed: 1337,
            preset: Preset::Reference,
            t: 8.0,
            width: 73,
            height: 41,
        },
        Job {
            seed: 42,
            preset: Preset::Tempest,
            t: 8.0,
            width: 64,
            height: 36,
        },
        Job {
            seed: 9001,
            preset: Preset::Bloom,
            t: 3.0,
            width: 57,
            height: 29,
        },
        Job {
            seed: 0,
            preset: Preset::Breeze,
            t: 8.0,
            width: 48,
            height: 32,
        },
        Job {
            seed: u64::MAX,
            preset: Preset::Reference,
            t: 1.5,
            width: 65,
            height: 33,
        },
        Job {
            seed: 7,
            preset: Preset::Bloom,
            t: 0.2,
            width: 33,
            height: 17,
        },
    ];
    let expected: Vec<Frame> = jobs.iter().copied().map(job_frame).collect();

    std::thread::scope(|scope| {
        let jobs = &jobs;
        let expected = &expected;
        let mut handles = Vec::new();
        for tid in 0..6usize {
            handles.push(scope.spawn(move || {
                for round in 0..2usize {
                    for k in 0..jobs.len() {
                        let idx = (tid * 3 + round * 2 + k) % jobs.len();
                        let got = job_frame(jobs[idx]);
                        assert_eq!(
                            (got.width(), got.height()),
                            (expected[idx].width(), expected[idx].height()),
                            "thread {tid} round {round} job {idx}: dimensions changed"
                        );
                        if got.pixels() != expected[idx].pixels() {
                            let diffs = frame_diff_count(&got, &expected[idx]);
                            panic!(
                                "thread {tid} round {round} job {idx} (seed {}): parallel render diverged from sequential reference at {diffs} pixels",
                                jobs[idx].seed
                            );
                        }
                    }
                }
            }));
        }
        for handle in handles {
            handle.join().expect("render worker thread panicked");
        }
    });
}
