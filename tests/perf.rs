//! Release performance smoke test, ignored by default.
//!
//! Run with:
//! `cargo test --release --test perf -- --ignored --nocapture`

use std::hint::black_box;
use std::time::Instant;

use moonmeadow::{SceneParams, render};

fn percentile_sorted(sorted: &[f64], fraction: f64) -> f64 {
    assert!(!sorted.is_empty());
    let rank = ((fraction * sorted.len() as f64).ceil() as usize).max(1);
    sorted[(rank - 1).min(sorted.len() - 1)]
}

#[test]
#[ignore = "performance measurement; run with --release --ignored --nocapture"]
fn render_160x80_stays_interactive() {
    let params = SceneParams {
        width: 160,
        height: 80,
        ..SceneParams::default()
    };

    for _ in 0..5 {
        let frame = render(black_box(8.0), black_box(1337), black_box(&params));
        black_box(&frame);
    }

    let times = [1.0f32, 3.0, 8.0];
    let iterations = 30usize;
    let mut samples_ms = Vec::with_capacity(iterations);
    for i in 0..iterations {
        let t = times[i % times.len()];
        let start = Instant::now();
        let frame = render(black_box(t), black_box(1337), black_box(&params));
        let elapsed = start.elapsed();
        black_box(&frame);
        samples_ms.push(elapsed.as_secs_f64() * 1000.0);
    }

    samples_ms.sort_by(f64::total_cmp);
    let mean_ms = samples_ms.iter().sum::<f64>() / samples_ms.len() as f64;
    let median_ms = samples_ms[samples_ms.len() / 2];
    let p95_ms = percentile_sorted(&samples_ms, 0.95);
    let max_ms = *samples_ms.last().expect("non-empty samples");
    println!(
        "perf: render 160x80 at t=[1,3,8] seed=1337 ({} samples, {}): mean={mean_ms:.3} ms, median={median_ms:.3} ms, p95={p95_ms:.3} ms, max={max_ms:.3} ms ({:.1} fps at median)",
        samples_ms.len(),
        if cfg!(debug_assertions) {
            "debug profile"
        } else {
            "release profile"
        },
        1000.0 / median_ms.max(1e-9),
    );

    assert!(
        mean_ms.is_finite() && mean_ms > 0.0,
        "invalid mean {mean_ms}"
    );
    let limit_ms = if cfg!(debug_assertions) { 100.0 } else { 33.0 };
    assert!(
        median_ms < limit_ms,
        "median render time {median_ms:.3} ms at 160x80 exceeds {limit_ms:.1} ms interactive budget (mean={mean_ms:.3}, p95={p95_ms:.3}, max={max_ms:.3})"
    );
}
