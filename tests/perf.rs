//! Release performance smoke tests, ignored by default.
//!
//! Run with:
//! `cargo test --release --test perf -- --ignored --nocapture`

mod common;

use std::hint::black_box;
use std::time::Instant;

use common::TempDir;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use moonmeadow::app::{Action, App, Overlay};
use moonmeadow::config::Config;
use moonmeadow::term::Cell;
use moonmeadow::{SceneParams, render};

fn percentile_sorted(sorted: &[f64], fraction: f64) -> f64 {
    assert!(!sorted.is_empty());
    let rank = ((fraction * sorted.len() as f64).ceil() as usize).max(1);
    sorted[(rank - 1).min(sorted.len() - 1)]
}

fn summarize(mut samples: Vec<f64>) -> (f64, f64, f64, f64) {
    assert!(!samples.is_empty());
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    samples.sort_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let p95 = percentile_sorted(&samples, 0.95);
    let max = *samples.last().expect("non-empty samples");
    (mean, median, p95, max)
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

// ---------------------------------------------------------------------------
// Independent full live-pipeline budget check
// ---------------------------------------------------------------------------

const FRAME_BUDGET_MS: f64 = 16.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveMode {
    /// HUD-only: no overlay, bottom HUD bar visible, animation running.
    Hud,
    /// Settings overlay open while a slider value changes every frame.
    Settings,
}

impl LiveMode {
    fn label(self) -> &'static str {
        match self {
            LiveMode::Hud => "HUD",
            LiveMode::Settings => "settings",
        }
    }
}

struct PipelineStats {
    frames: usize,
    mean_ms: f64,
    median_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    bytes_per_frame: f64,
    changed_frames: usize,
}

/// Measure the full live frame path through public APIs:
/// scene render + half-block conversion + HUD/overlay paint + diff encode
/// (`App::redraw_into`, reusing the cell and byte buffers).
///
/// `height` is the requested pixel height. For odd heights (220x185) the app
/// uses `ceil(height / 2)` terminal rows, with the bottom pixel padding black;
/// live terminals normally produce even pixel heights.
fn measure_live_pipeline(
    width: u32,
    height: u32,
    mode: LiveMode,
    warmup: usize,
    frames: usize,
) -> PipelineStats {
    let temp = TempDir::new("live-pipeline");
    let config = Config::default();
    let cols = u16::try_from(width).expect("width fits terminal cols");
    let rows = u16::try_from(height.div_ceil(2)).expect("height fits terminal rows");
    let mut app = App::new(&config, temp.join("unused.toml"), cols, rows);
    // Exact pixel frame size (including odd preview heights like 220x185);
    // App::compose_into pads/fits the cell grid via ceil(height / 2) rows.
    app.scene.width = width;
    app.scene.height = height;
    app.scene.normalize();
    app.seed = 1337;
    app.fps = 60;
    app.hud = true;
    app.local_t = 8.0;
    match mode {
        LiveMode::Hud => {
            app.overlay = Overlay::None;
        }
        LiveMode::Settings => {
            app.overlay = Overlay::Settings;
            // Row 10 is the `bloom` slider: alternating Right/Left changes the
            // value, the scene response, the slider bar and the value text
            // on every frame.
            app.selected = 10;
        }
    }

    let mut cells: Vec<Cell> = Vec::new();
    let mut out: Vec<u8> = Vec::new();
    let mut samples_ms = Vec::with_capacity(frames);
    let mut bytes_total = 0usize;
    let mut changed_frames = 0usize;

    for i in 0..(warmup + frames) {
        app.local_t = 8.0 + i as f32 / 60.0;
        let measured = i >= warmup;
        let start = Instant::now();
        let key_action = if mode == LiveMode::Settings {
            let code = if i % 2 == 0 {
                KeyCode::Right
            } else {
                KeyCode::Left
            };
            Some(app.handle_key(KeyEvent::new(code, KeyModifiers::NONE)))
        } else {
            None
        };
        let changed = app.redraw_into(&mut cells, &mut out);
        let elapsed = start.elapsed();
        black_box(out.len());

        if measured {
            samples_ms.push(elapsed.as_secs_f64() * 1000.0);
            bytes_total += out.len();
            if changed {
                changed_frames += 1;
            }
            if let Some(action) = key_action {
                assert_eq!(action, Action::Redraw, "slider key should request a redraw");
            }
            assert_eq!(
                changed,
                !out.is_empty(),
                "redraw_into must report true exactly when bytes were emitted"
            );
        }
    }

    let (mean_ms, median_ms, p95_ms, max_ms) = summarize(samples_ms);
    PipelineStats {
        frames,
        mean_ms,
        median_ms,
        p95_ms,
        max_ms,
        bytes_per_frame: bytes_total as f64 / frames as f64,
        changed_frames,
    }
}

#[test]
#[ignore = "60 fps live-pipeline measurement; run with --release --ignored --nocapture"]
fn live_pipeline_60fps_budget() {
    println!();
    println!(
        "full live pipeline via App::redraw_into (t~8s, seed 1337, {} profile, 10 warmup + 90 measured frames)",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    println!(
        "{:<9} {:>8} {:>6} {:>9} {:>10} {:>8} {:>8} {:>8} {:>8} {:>11} {:>8} {:>8}",
        "frame",
        "mode",
        "frames",
        "mean_ms",
        "median_ms",
        "p95_ms",
        "max_ms",
        "mean_fps",
        "med_fps",
        "bytes/frame",
        "changed",
        "<=16.6ms"
    );

    let mut failures = Vec::new();
    for (width, height) in [(160u32, 80u32), (160, 90), (220, 185), (240, 120)] {
        for mode in [LiveMode::Hud, LiveMode::Settings] {
            let stats = measure_live_pipeline(width, height, mode, 10, 90);
            let mean_ok = stats.mean_ms <= FRAME_BUDGET_MS;
            let p95_ok = stats.p95_ms <= FRAME_BUDGET_MS;
            let budget_label = if mean_ok && p95_ok {
                "yes"
            } else if mean_ok {
                "p95-over"
            } else {
                "over"
            };
            println!(
                "{:<9} {:>8} {:>6} {:>9.3} {:>10.3} {:>8.3} {:>8.3} {:>8.1} {:>8.1} {:>11.1} {:>8} {:>8}",
                format!("{width}x{height}"),
                mode.label(),
                stats.frames,
                stats.mean_ms,
                stats.median_ms,
                stats.p95_ms,
                stats.max_ms,
                1000.0 / stats.mean_ms.max(1e-9),
                1000.0 / stats.median_ms.max(1e-9),
                stats.bytes_per_frame,
                format!("{}/{}", stats.changed_frames, stats.frames),
                budget_label
            );
            if stats.changed_frames == 0 || stats.bytes_per_frame <= 0.0 {
                failures.push(format!(
                    "{width}x{height} {}: no frames changed/emitted bytes",
                    mode.label()
                ));
            }
            // Generous sanity guard only: no tight CI-flaky timing assertion.
            if !(stats.mean_ms.is_finite() && stats.mean_ms < 100.0) {
                failures.push(format!(
                    "{width}x{height} {}: absurd mean frame time {:.3} ms",
                    mode.label(),
                    stats.mean_ms
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "live-pipeline sanity failures:\n{}",
        failures.join("\n")
    );
}
