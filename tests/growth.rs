//! Growth curve and frame-level meadow growth tests.

use moonmeadow::scene::growth_coverage;
use moonmeadow::{Frame, Preset, SceneParams, render};

#[derive(Clone, Copy, Debug)]
struct MeadowStats {
    /// Mean green channel over the bottom 45% of the frame.
    avg_green: f64,
    /// Green-dominant pixels in that region.
    green_dominant: u64,
    /// Total pixels in the whole frame.
    frame_pixels: u64,
    /// Pixels sampled in the meadow region.
    region_pixels: u64,
}

/// Green-dominant means clearly green rather than just bright: g >= 40 and
/// g exceeds both r and b by more than 20.
fn is_green_dominant(p: moonmeadow::Rgb) -> bool {
    p.g >= 40 && p.g > p.r.saturating_add(20) && p.g > p.b.saturating_add(20)
}

fn meadow_stats(frame: &Frame) -> MeadowStats {
    let w = frame.width();
    let h = frame.height();
    let y_start = (h * 55) / 100; // bottom 45% of the scene
    let mut sum_green = 0u64;
    let mut green_dominant = 0u64;
    let mut region_pixels = 0u64;
    for y in y_start..h {
        for x in 0..w {
            let p = frame.pixel(x, y);
            sum_green += p.g as u64;
            region_pixels += 1;
            if is_green_dominant(p) {
                green_dominant += 1;
            }
        }
    }
    let avg_green = if region_pixels == 0 {
        0.0
    } else {
        sum_green as f64 / region_pixels as f64
    };
    MeadowStats {
        avg_green,
        green_dominant,
        frame_pixels: w as u64 * h as u64,
        region_pixels,
    }
}

fn default_params(width: u32, height: u32) -> SceneParams {
    SceneParams {
        width,
        height,
        ..SceneParams::default()
    }
}

#[test]
fn coverage_is_monotonic_bounded_and_saturates_for_all_presets() {
    for preset in Preset::ALL {
        let params = preset.params();
        assert!(
            growth_coverage(0.0, &params) <= 0.02,
            "{preset:?}: coverage at t=0 must be ~0, got {}",
            growth_coverage(0.0, &params)
        );
        assert!(
            growth_coverage(-1.0, &params) <= 0.02,
            "{preset:?}: coverage at t=-1 must be ~0, got {}",
            growth_coverage(-1.0, &params)
        );

        let mut prev = -1.0f32;
        for step in 0..=120 {
            let t = step as f32 * 0.1;
            let c = growth_coverage(t, &params);
            assert!(
                c.is_finite(),
                "{preset:?}: coverage at t={t} must be finite, got {c}"
            );
            assert!(
                (0.0..=1.0).contains(&c),
                "{preset:?}: coverage at t={t} outside 0..=1: {c}"
            );
            assert!(
                c + 1e-6 >= prev,
                "{preset:?}: coverage decreased at t={t}: {prev} -> {c}"
            );
            prev = c;
        }

        let at_8 = growth_coverage(8.0, &params);
        assert!(
            at_8 >= 0.98,
            "{preset:?}: coverage at t=8 should be mature (>=0.98), got {at_8}"
        );
        let at_20 = growth_coverage(20.0, &params);
        assert!(
            at_20 >= 0.98,
            "{preset:?}: coverage at t=20 should stay mature (>=0.98), got {at_20}"
        );
        assert!(
            (at_20 - 1.0).abs() <= 1e-6,
            "{preset:?}: coverage at t=20 must stay at 1.0 after maturity, got {at_20}"
        );
        assert!(
            at_20 + 1e-6 >= at_8,
            "{preset:?}: coverage shrank after maturity: t=8 {at_8} -> t=20 {at_20}"
        );
    }
}

#[test]
fn doubling_growth_speed_grows_faster_between_2_and_4_seconds() {
    let base = SceneParams::default();
    let mut fast = base.clone();
    fast.growth_speed = 2.0;

    for step in 0..=8 {
        let t = 2.0 + step as f32 * 0.25;
        let slow_c = growth_coverage(t, &base);
        let fast_c = growth_coverage(t, &fast);
        assert!(
            fast_c.is_finite() && (0.0..=1.0).contains(&fast_c),
            "fast coverage at t={t} invalid: {fast_c}"
        );
        assert!(
            fast_c > slow_c,
            "growth_speed=2 should grow faster than 1 at t={t}: fast={fast_c}, slow={slow_c}"
        );
    }

    let fast_at_4 = growth_coverage(4.0, &fast);
    assert!(
        fast_at_4 >= 0.98,
        "growth_speed=2 should be mature by 4 s (6 s / 2), got {fast_at_4}"
    );
}

#[test]
fn meadow_becomes_substantially_greener_and_brighter_as_it_grows() {
    let params = default_params(120, 60);
    let early = render(0.4, 1337, &params);
    let mid = render(2.0, 1337, &params);
    let mature = render(7.0, 1337, &params);
    let e = meadow_stats(&early);
    let m = meadow_stats(&mid);
    let l = meadow_stats(&mature);
    assert_eq!(e.region_pixels, m.region_pixels);
    assert_eq!(m.region_pixels, l.region_pixels);
    assert!(e.region_pixels > 0);
    let fmt = |s: MeadowStats| {
        format!(
            "avg_green={:.2}, green_dominant={} ({:.2}% of frame)",
            s.avg_green,
            s.green_dominant,
            100.0 * s.green_dominant as f64 / s.frame_pixels.max(1) as f64
        )
    };
    let diag = format!(
        "early(0.4s) [{}]; mid(2.0s) [{}]; mature(7.0s) [{}]",
        fmt(e),
        fmt(m),
        fmt(l)
    );

    assert!(
        l.avg_green >= 20.0,
        "mature meadow is too dark/greenless: expected mean green >= 20 over bottom 45%, got {:.2}; {diag}",
        l.avg_green
    );
    assert!(
        e.avg_green * 2.0 <= l.avg_green,
        "t=0.4 meadow should be at most half as green/bright as t=7: {diag}"
    );
    assert!(
        m.avg_green >= e.avg_green + 3.0,
        "t=2.0 meadow must be clearly greener than t=0.4 (>= +3 mean green levels): {diag}"
    );
    assert!(
        l.avg_green >= m.avg_green + 8.0,
        "t=7.0 meadow must be clearly greener than t=2.0 (>= +8 mean green levels): {diag}"
    );

    assert!(
        l.green_dominant * 100 >= l.frame_pixels * 10,
        "mature frame must have a visible meadow (>=10% of all pixels green-dominant): {diag}"
    );
    assert!(
        m.green_dominant > e.green_dominant,
        "mid-growth frame must contain more green-dominant pixels than early frame: {diag}"
    );
    assert!(
        l.green_dominant >= m.green_dominant + l.frame_pixels / 50,
        "mature frame must have clearly more green-dominant pixels than mid-growth (>= +2% of frame): {diag}"
    );

    // The coverage curve itself should also reflect this progression.
    let c_early = growth_coverage(0.4, &params);
    let c_mid = growth_coverage(2.0, &params);
    let c_late = growth_coverage(7.0, &params);
    assert!(
        c_early < c_mid && c_mid < c_late,
        "coverage should rise from 0.4 -> 2.0 -> 7.0 s: {c_early} -> {c_mid} -> {c_late}"
    );
    assert!(
        c_late >= 0.98,
        "coverage at t=7 should be mature, got {c_late}"
    );
}

#[test]
fn growth_speed_changes_rendered_meadow_progress() {
    let base = default_params(120, 60);
    let mut fast = base.clone();
    fast.growth_speed = 2.0;
    let slow_frame = render(2.0, 1337, &base);
    let fast_frame = render(2.0, 1337, &fast);
    let s = meadow_stats(&slow_frame);
    let f = meadow_stats(&fast_frame);
    let diag = format!(
        "at t=2.0: speed=1 avg_green={:.2} green_dominant={}; speed=2 avg_green={:.2} green_dominant={}",
        s.avg_green, s.green_dominant, f.avg_green, f.green_dominant
    );
    assert!(
        f.avg_green >= s.avg_green * 1.25 + 1.0,
        "growth_speed=2 should produce a clearly greener meadow at t=2.0: {diag}"
    );
    assert!(
        f.green_dominant > s.green_dominant,
        "growth_speed=2 should have more green-dominant pixels at t=2.0: {diag}"
    );
}

#[test]
fn mature_frames_keep_moving_after_growth_saturates() {
    let params = default_params(96, 48);
    for t in [7.0f32, 9.0, 20.0] {
        let c = growth_coverage(t, &params);
        assert!(
            c >= 0.98,
            "coverage at t={t} should remain saturated, got {c}"
        );
    }
    let at_7 = render(7.0, 1337, &params);
    let at_9 = render(9.0, 1337, &params);
    assert_eq!(
        (at_7.width(), at_7.height()),
        (at_9.width(), at_9.height()),
        "mature frame dimensions must be stable"
    );
    if at_7.pixels() == at_9.pixels() {
        panic!(
            "mature frames at t=7 and t=9 are pixel-identical; wind/light should keep animating after growth saturates"
        );
    }
}
