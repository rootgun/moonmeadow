//! Release benchmark harness for `moonmeadow` (configured with
//! `harness = false` in Cargo.toml).
//!
//! Run with: `cargo bench`

use std::hint::black_box;
use std::time::Instant;

use moonmeadow::term::{DiffEncoder, frame_to_cells};
use moonmeadow::{SceneParams, render};

const SEED: u64 = 1337;
const TIMES: [f32; 3] = [1.0, 3.0, 8.0];
/// (pixels wide, pixels high); live terminal frames use width = columns and
/// height = 2 * rows. 160x90 and 220x185 are the review/preview sizes (the
/// latter maps to 93 cell rows with one padded bottom pixel).
const SIZES: [(u32, u32); 6] = [
    (120, 72),
    (160, 80),
    (160, 90),
    (220, 185),
    (240, 120),
    (320, 160),
];

const WARMUP_ITERS: usize = 3;
const MIN_ITERS: usize = 5;
const MAX_ITERS: usize = 25;
const TARGET_MEASURE_MS: f64 = 250.0;

const LIVE_SIZES: [(u32, u32); 3] = [(160, 80), (220, 185), (240, 120)];
const LIVE_FRAMES: usize = 60;

#[derive(Clone, Copy, Debug)]
struct Stats {
    mean_ms: f64,
    median_ms: f64,
    p95_ms: f64,
    max_ms: f64,
}

fn percentile_sorted(sorted: &[f64], fraction: f64) -> f64 {
    assert!(!sorted.is_empty());
    let rank = ((fraction * sorted.len() as f64).ceil() as usize).max(1);
    sorted[(rank - 1).min(sorted.len() - 1)]
}

fn compute_stats(mut samples: Vec<f64>) -> Stats {
    assert!(!samples.is_empty(), "need at least one timing sample");
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    let mean_ms = samples.iter().sum::<f64>() / n as f64;
    let median_ms = if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) / 2.0
    };
    let p95_ms = percentile_sorted(&samples, 0.95);
    let max_ms = *samples.last().expect("non-empty");
    Stats {
        mean_ms,
        median_ms,
        p95_ms,
        max_ms,
    }
}

fn fps(ms: f64) -> f64 {
    1000.0 / ms.max(1e-9)
}

fn size_label(width: u32, height: u32) -> String {
    format!("{width}x{height}")
}

fn cell_label(width: u32, height: u32) -> String {
    format!("{width}x{}", height.div_ceil(2))
}

fn render_params(width: u32, height: u32) -> SceneParams {
    SceneParams {
        width,
        height,
        ..SceneParams::default()
    }
}

fn bench_render() -> Vec<String> {
    println!();
    println!("render(t, seed={SEED}) - release benchmark");
    println!(
        "{:<9} {:>7} {:>8} {:>4} {:>5} {:>9} {:>9} {:>8} {:>8} {:>9} {:>10}",
        "size",
        "pixels",
        "cells",
        "t_s",
        "iters",
        "mean_ms",
        "median_ms",
        "p95_ms",
        "max_ms",
        "mean_fps",
        "median_fps"
    );

    let mut failures = Vec::new();
    for (width, height) in SIZES {
        let params = render_params(width, height);
        let size = size_label(width, height);
        let cells = cell_label(width, height);
        for t in TIMES {
            // Warm up and use the warm timing to choose a modest iteration count
            // so a slow machine still finishes well under the time budget.
            let probe_start = Instant::now();
            for _ in 0..WARMUP_ITERS {
                let frame = render(black_box(t), black_box(SEED), black_box(&params));
                black_box(&frame);
            }
            let probe_ms = probe_start.elapsed().as_secs_f64() * 1000.0 / WARMUP_ITERS as f64;
            let iters = ((TARGET_MEASURE_MS / probe_ms.max(0.001)).ceil() as usize)
                .clamp(MIN_ITERS, MAX_ITERS);

            let mut samples = Vec::with_capacity(iters);
            for _ in 0..iters {
                let start = Instant::now();
                let frame = render(black_box(t), black_box(SEED), black_box(&params));
                let elapsed = start.elapsed();
                black_box(&frame);
                samples.push(elapsed.as_secs_f64() * 1000.0);
            }
            let stats = compute_stats(samples);
            println!(
                "{:<9} {:>7} {:>8} {:>4.1} {:>5} {:>9.3} {:>9.3} {:>8.3} {:>8.3} {:>9.1} {:>10.1}",
                size,
                width as u64 * height as u64,
                cells,
                t,
                iters,
                stats.mean_ms,
                stats.median_ms,
                stats.p95_ms,
                stats.max_ms,
                fps(stats.mean_ms),
                fps(stats.median_ms)
            );
            if (width, height) == (160, 80) && stats.mean_ms > 100.0 {
                failures.push(format!(
                    "absurd render time at 160x80 t={t}: mean {:.2} ms > 100 ms",
                    stats.mean_ms
                ));
            }
        }
    }
    failures
}

struct LiveResult {
    width: u32,
    height: u32,
    frames: usize,
    stats: Stats,
    total_bytes: usize,
    average_bytes: f64,
    steady_bytes: f64,
    empty_frames: usize,
}

fn bench_live_size(width: u32, height: u32) -> LiveResult {
    let params = render_params(width, height);
    let cols = width as u16;
    let rows = height.div_ceil(2) as u16;

    // Warm up on a throwaway encoder so the measured encoder starts clean.
    {
        let mut warm = DiffEncoder::new(cols, rows);
        for i in 0..3 {
            let t = i as f32 / 60.0;
            let frame = render(t, SEED, &params);
            black_box(warm.render(&frame));
        }
    }

    let mut encoder = DiffEncoder::new(cols, rows);
    let mut samples = Vec::with_capacity(LIVE_FRAMES);
    let mut total_bytes = 0usize;
    let mut first_bytes = 0usize;
    let mut empty_frames = 0usize;

    for i in 0..LIVE_FRAMES {
        let t = i as f32 / 60.0;
        let start = Instant::now();
        let frame = render(black_box(t), black_box(SEED), black_box(&params));
        // Exercise both live entry points back-to-back on successive frames:
        // DiffEncoder::render (which converts internally) and the explicit
        // frame_to_cells + DiffEncoder::encode path.
        let bytes = if i % 2 == 0 {
            black_box(encoder.render(black_box(&frame)))
        } else {
            let cells = frame_to_cells(&frame);
            black_box(encoder.encode(black_box(&cells)))
        };
        let elapsed = start.elapsed();
        samples.push(elapsed.as_secs_f64() * 1000.0);
        let len = bytes.len();
        if i == 0 {
            first_bytes = len;
        }
        if len == 0 {
            empty_frames += 1;
        }
        total_bytes += len;
        black_box(len);
    }

    let stats = compute_stats(samples);
    let steady_frames = LIVE_FRAMES.saturating_sub(1).max(1);
    let average_bytes = total_bytes as f64 / LIVE_FRAMES as f64;
    let steady_bytes = total_bytes.saturating_sub(first_bytes) as f64 / steady_frames as f64;
    LiveResult {
        width,
        height,
        frames: LIVE_FRAMES,
        stats,
        total_bytes,
        average_bytes,
        steady_bytes,
        empty_frames,
    }
}

fn bench_live() -> Vec<String> {
    println!();
    println!(
        "live encode path (render + half-block cells + DiffEncoder, {LIVE_FRAMES} frames @ 60 fps, seed {SEED}, alternating render()/encode())"
    );
    println!(
        "{:<9} {:>7} {:>8} {:>6} {:>12} {:>12} {:>10} {:>10} {:>14} {:>14} {:>9}",
        "size",
        "pixels",
        "cells",
        "frames",
        "mean_ms/f",
        "median_ms/f",
        "p95_ms/f",
        "max_ms/f",
        "bytes/frame",
        "steady_B/f",
        "empty_f"
    );

    let mut failures = Vec::new();
    for (width, height) in LIVE_SIZES {
        let r = bench_live_size(width, height);
        println!(
            "{:<9} {:>7} {:>8} {:>6} {:>12.3} {:>12.3} {:>10.3} {:>10.3} {:>14.1} {:>14.1} {:>9}",
            size_label(r.width, r.height),
            r.width as u64 * r.height as u64,
            cell_label(r.width, r.height),
            r.frames,
            r.stats.mean_ms,
            r.stats.median_ms,
            r.stats.p95_ms,
            r.stats.max_ms,
            r.average_bytes,
            r.steady_bytes,
            r.empty_frames
        );
        if (width, height) == (160, 80) && r.stats.mean_ms > 100.0 {
            failures.push(format!(
                "absurd live-path time at 160x80: mean {:.2} ms/frame > 100 ms ({} bytes total)",
                r.stats.mean_ms, r.total_bytes
            ));
        }
    }
    failures
}

fn main() {
    let mut failures = bench_render();
    if failures.is_empty() {
        failures.extend(bench_live());
    } else {
        eprintln!("skipping live encode benchmark because render sanity bounds failed");
    }

    if !failures.is_empty() {
        for failure in &failures {
            eprintln!("benchmark sanity failure: {failure}");
        }
        std::process::exit(1);
    }
}
