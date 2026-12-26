//! End-to-end golden PNG fixtures generated through the CLI.
//!
//! Run normally to compare against `tests/fixtures/golden/<name>.png`.
//! Regenerate with `UPDATE_GOLDEN=1 cargo test --test golden`; generation
//! refuses to bless empty/all-black/stub-like output.

mod common;

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use common::{TempDir, decode_png, png_header};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContentKind {
    Early,
    Growing,
    Full,
}

struct GoldenCase {
    name: &'static str,
    args: &'static [&'static str],
    width: u32,
    height: u32,
    content: ContentKind,
}

const CASES: &[GoldenCase] = &[
    GoldenCase {
        name: "reference_early",
        args: &[
            "--frame", "0.5", "--width", "120", "--height", "34", "--seed", "1337",
        ],
        width: 120,
        height: 68,
        content: ContentKind::Early,
    },
    GoldenCase {
        name: "reference_growing",
        args: &[
            "--frame", "2.5", "--width", "120", "--height", "34", "--seed", "1337",
        ],
        width: 120,
        height: 68,
        content: ContentKind::Growing,
    },
    GoldenCase {
        name: "reference_full",
        args: &[
            "--frame", "8.0", "--width", "140", "--height", "40", "--seed", "1337",
        ],
        width: 140,
        height: 80,
        content: ContentKind::Full,
    },
    GoldenCase {
        name: "seed42_full",
        args: &[
            "--frame", "8.0", "--width", "110", "--height", "32", "--seed", "42",
        ],
        width: 110,
        height: 64,
        content: ContentKind::Full,
    },
    GoldenCase {
        name: "tempest_full",
        args: &[
            "--frame", "8.0", "--width", "120", "--height", "34", "--seed", "1337", "--preset",
            "tempest",
        ],
        width: 120,
        height: 68,
        content: ContentKind::Full,
    },
    GoldenCase {
        name: "bloom_full",
        args: &[
            "--frame", "8.0", "--width", "120", "--height", "34", "--seed", "1337", "--preset",
            "bloom",
        ],
        width: 120,
        height: 68,
        content: ContentKind::Full,
    },
    GoldenCase {
        // Square pixel aspect: guards the H-anchored, aspect-invariant moon
        // pairing (92 columns x 46 terminal rows = 92x92 pixels).
        name: "square_full",
        args: &[
            "--frame", "8.0", "--width", "92", "--height", "46", "--seed", "1337",
        ],
        width: 92,
        height: 92,
        content: ContentKind::Full,
    },
];

fn case_by_name(name: &str) -> &'static GoldenCase {
    CASES
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("unknown golden case {name}"))
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("golden")
}

fn fixture_path(case: &GoldenCase) -> PathBuf {
    fixture_dir().join(format!("{}.png", case.name))
}

fn update_mode() -> bool {
    std::env::var_os("UPDATE_GOLDEN").is_some_and(|value| value.to_str() == Some("1"))
}

static FIXTURE_IO_LOCK: Mutex<()> = Mutex::new(());

struct Rendered {
    bytes: Vec<u8>,
    pixels: Vec<[u8; 3]>,
}

fn check_png_bytes(case: &GoldenCase, bytes: &[u8], what: &str) -> Vec<[u8; 3]> {
    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    assert!(
        bytes.starts_with(PNG_SIGNATURE),
        "golden case '{}': {what} does not start with the PNG signature",
        case.name
    );
    let header = png_header(bytes).unwrap_or_else(|e| {
        panic!(
            "golden case '{}': {what} has an invalid PNG header: {e}",
            case.name
        )
    });
    assert_eq!(
        header.bit_depth, 8,
        "golden case '{}': {what} must be 8-bit, got {}",
        case.name, header.bit_depth
    );
    assert_eq!(
        header.color_type, 2,
        "golden case '{}': {what} must be RGB8 (colour type 2), got colour type {}",
        case.name, header.color_type
    );
    assert_eq!(
        (header.width, header.height),
        (case.width, case.height),
        "golden case '{}': {what} has dimensions {}x{}, expected {}x{}",
        case.name,
        header.width,
        header.height,
        case.width,
        case.height
    );
    let (w, h, pixels) = decode_png(bytes)
        .unwrap_or_else(|e| panic!("golden case '{}': cannot decode {what}: {e}", case.name));
    assert_eq!(
        (w, h),
        (case.width, case.height),
        "golden case '{}': decoded {what} dimensions disagree with expectation",
        case.name
    );
    assert_eq!(
        pixels.len(),
        (case.width as usize) * (case.height as usize),
        "golden case '{}': decoded {what} pixel count mismatch",
        case.name
    );
    pixels
}

fn render_case(case: &GoldenCase) -> Rendered {
    let temp = TempDir::new(&format!("golden-{}", case.name));
    let home = temp.join("home");
    let xdg = temp.join("xdg");
    fs::create_dir_all(&home).expect("create fake HOME");
    fs::create_dir_all(&xdg).expect("create fake XDG_CONFIG_HOME");
    let config = temp.join("config.toml"); // deliberately missing
    let out = temp.join("actual.png");

    let mut args: Vec<OsString> = case.args.iter().map(OsString::from).collect();
    args.push(OsString::from("--config"));
    args.push(config.as_os_str().to_os_string());
    args.push(OsString::from("--out"));
    args.push(out.as_os_str().to_os_string());

    let output = Command::new(env!("CARGO_BIN_EXE_moonmeadow"))
        .args(&args)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("TERM", "xterm-256color")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("golden case '{}': failed to spawn binary: {e}", case.name));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "golden case '{}': CLI failed with status {:?}\n  args: {:?}\n  stdout: {stdout:?}\n  stderr: {stderr:?}",
        case.name,
        output.status,
        args
    );
    assert!(
        output.stdout.is_empty(),
        "golden case '{}': headless CLI must not print to stdout, got {stdout:?}",
        case.name
    );
    assert!(
        output.stderr.is_empty(),
        "golden case '{}': headless CLI must not print to stderr, got {stderr:?}",
        case.name
    );
    assert!(
        !config.exists(),
        "golden case '{}': headless CLI must not create config {}",
        case.name,
        config.display()
    );

    let bytes = fs::read(&out).unwrap_or_else(|e| {
        panic!(
            "golden case '{}': CLI exited 0 but output {} is unreadable: {e}",
            case.name,
            out.display()
        )
    });
    let pixels = check_png_bytes(case, &bytes, "CLI output");
    Rendered { bytes, pixels }
}

#[derive(Clone, Copy, Debug)]
struct ImageStats {
    total: usize,
    non_black: usize,
    green_dominant: usize,
    red_moon: usize,
}

fn image_stats(pixels: &[[u8; 3]]) -> ImageStats {
    let mut stats = ImageStats {
        total: pixels.len(),
        non_black: 0,
        green_dominant: 0,
        red_moon: 0,
    };
    for &[r, g, b] in pixels {
        if r != 0 || g != 0 || b != 0 {
            stats.non_black += 1;
        }
        if g >= 40 && g > r.saturating_add(20) && g > b.saturating_add(20) {
            stats.green_dominant += 1;
        }
        if r > 120 && g < 100 {
            stats.red_moon += 1;
        }
    }
    stats
}

/// Refuse to bless/compare against an empty, all-black, moonless or meadowless
/// frame. Thresholds are deliberately conservative so a real scene passes,
/// while a stub or grossly broken render cannot be enshrined as a fixture.
fn validate_content(case: &GoldenCase, pixels: &[[u8; 3]]) -> Result<ImageStats, String> {
    let stats = image_stats(pixels);
    let detail = format!(
        "{}x{} image: non_black={}/{}, green_dominant={}, red_moon={}",
        case.width, case.height, stats.non_black, stats.total, stats.green_dominant, stats.red_moon
    );
    match case.content {
        ContentKind::Early => {
            if stats.non_black * 1000 < stats.total {
                return Err(format!(
                    "early frame is essentially black (<0.1% non-black pixels): {detail}"
                ));
            }
            if stats.red_moon < 6 {
                return Err(format!(
                    "early frame is missing the red crescent moons (need >=6 red pixels): {detail}"
                ));
            }
        }
        ContentKind::Growing => {
            if stats.non_black * 100 < stats.total {
                return Err(format!(
                    "growing frame is almost empty (<1% non-black pixels): {detail}"
                ));
            }
            if stats.red_moon < 6 {
                return Err(format!(
                    "growing frame is missing the red crescent moons (need >=6 red pixels): {detail}"
                ));
            }
            if stats.green_dominant < stats.total / 200 {
                return Err(format!(
                    "growing frame has too few green meadow pixels (need >=0.5% of pixels): {detail}"
                ));
            }
        }
        ContentKind::Full => {
            if stats.green_dominant * 100 < stats.total * 10 {
                return Err(format!(
                    "mature frame has no substantial green meadow (need >=10% green-dominant pixels): {detail}"
                ));
            }
            if stats.non_black * 100 < stats.total * 10 {
                return Err(format!(
                    "mature frame is nearly black (need >=10% non-black pixels): {detail}"
                ));
            }
            if stats.red_moon < 6 {
                return Err(format!(
                    "mature frame is missing the red crescent moons (need >=6 red pixels): {detail}"
                ));
            }
        }
    }
    Ok(stats)
}

fn percentile_u8(values: &mut [u8], percentile: f64) -> u8 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let rank = ((percentile / 100.0) * values.len() as f64).ceil() as usize;
    values[rank.saturating_sub(1).min(values.len() - 1)]
}

fn compare_pixels(
    case: &GoldenCase,
    fixture_path: &Path,
    fixture: &[[u8; 3]],
    actual: &[[u8; 3]],
) -> Result<(), String> {
    assert_eq!(
        fixture.len(),
        actual.len(),
        "golden case '{}': pixel counts differ despite equal dimensions",
        case.name
    );
    let n = fixture.len();
    if n == 0 {
        return Err(format!(
            "golden case '{}': empty image cannot be compared",
            case.name
        ));
    }

    let mut sum_abs = 0u64;
    let mut channel_abs = Vec::with_capacity(n * 3);
    let mut pixel_max = Vec::with_capacity(n);
    let mut over12 = 0usize;
    let mut max_diff = 0u8;
    let mut worst_index = 0usize;

    for i in 0..n {
        let mut pmax = 0u8;
        for c in 0..3 {
            let d = (fixture[i][c] as i16 - actual[i][c] as i16).unsigned_abs() as u8;
            sum_abs += d as u64;
            channel_abs.push(d);
            pmax = pmax.max(d);
        }
        pixel_max.push(pmax);
        if pmax > 12 {
            over12 += 1;
        }
        if pmax > max_diff {
            max_diff = pmax;
            worst_index = i;
        }
    }

    let mean_abs = sum_abs as f64 / (n * 3) as f64;
    let p99_abs = percentile_u8(&mut channel_abs, 99.0);
    let p99_pixel = percentile_u8(&mut pixel_max, 99.0);
    let over_limit_count = over12 * 100 > n; // > 1% of pixels
    let over_limit_mean = mean_abs > 1.5;
    let over_limit_max = max_diff > 48;

    if over_limit_count || over_limit_mean || over_limit_max {
        let width = case.width as usize;
        let worst_x = worst_index % width;
        let worst_y = worst_index / width;
        return Err(format!(
            "golden mismatch for '{}' ({}): mean_abs={mean_abs:.4} (limit 1.5), p99_abs={p99_abs}, p99_pixel_max={p99_pixel}, max_diff={max_diff} (limit 48), pixels_with_channel_diff>12={over12}/{n} ({:.3}%, limit 1.0%), worst pixel at ({worst_x},{worst_y}): fixture={:?} actual={:?}",
            case.name,
            fixture_path.display(),
            over12 as f64 * 100.0 / n as f64,
            fixture[worst_index],
            actual[worst_index],
        ));
    }
    Ok(())
}

fn run_case(case: &GoldenCase) {
    let path = fixture_path(case);

    if update_mode() {
        let rendered = render_case(case);
        let stats = match validate_content(case, &rendered.pixels) {
            Ok(stats) => stats,
            Err(reason) => panic!(
                "refusing to bless golden fixture '{}': {reason}\n\
                 No fixture was written and existing fixtures were left untouched. \
                 Generate golden fixtures only after the scene renders real (non-black) art.",
                case.name
            ),
        };
        let _guard = FIXTURE_IO_LOCK.lock().unwrap();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|e| {
                panic!(
                    "failed to create golden fixture directory {}: {e}",
                    parent.display()
                )
            });
        }
        fs::write(&path, &rendered.bytes)
            .unwrap_or_else(|e| panic!("failed to write golden fixture {}: {e}", path.display()));
        println!(
            "updated golden fixture '{}': {} bytes, {}x{}, non_black={}, green_dominant={}, red_moon={}",
            case.name,
            rendered.bytes.len(),
            case.width,
            case.height,
            stats.non_black,
            stats.green_dominant,
            stats.red_moon
        );
        return;
    }

    let fixture_bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => panic!(
            "golden fixture missing: {}\nGenerate fixtures with: UPDATE_GOLDEN=1 cargo test --test golden",
            path.display()
        ),
        Err(e) => panic!("failed to read golden fixture {}: {e}", path.display()),
    };
    let fixture_pixels = check_png_bytes(case, &fixture_bytes, "golden fixture");
    if let Err(reason) = validate_content(case, &fixture_pixels) {
        panic!(
            "golden fixture '{}' is invalid: {reason}\nRefusing to compare against a stub/blank fixture. \
             Regenerate with UPDATE_GOLDEN=1 cargo test --test golden only after the scene is implemented.",
            case.name
        );
    }

    let rendered = render_case(case);
    if let Err(reason) = validate_content(case, &rendered.pixels) {
        panic!(
            "golden case '{}': current CLI output failed the non-empty visual sanity check: {reason}\n\
             Refusing to compare; the renderer is probably still a stub or regressed to black.",
            case.name
        );
    }

    if let Err(report) = compare_pixels(case, &path, &fixture_pixels, &rendered.pixels) {
        panic!("{report}");
    }
}

#[test]
fn golden_content_guard_rejects_black_and_blank_images() {
    for case in CASES {
        let count = (case.width as usize) * (case.height as usize);
        let black = vec![[0u8, 0, 0]; count];
        let err = validate_content(case, &black)
            .expect_err("all-black image must never be blessed or compared as valid");
        assert!(!err.is_empty());
        let white = vec![[255u8, 255, 255]; count];
        validate_content(case, &white)
            .expect_err("plain white image has no meadow or red moons and must be rejected");
    }

    // A synthetic frame with a green lower half and red upper pixels satisfies
    // the full-frame guard; this keeps the guard itself honest.
    let case = case_by_name("reference_full");
    let w = case.width as usize;
    let h = case.height as usize;
    let mut synthetic = vec![[0u8, 0, 0]; w * h];
    for y in (h * 55 / 100)..h {
        for x in 0..w {
            synthetic[y * w + x] = [10, 80, 20];
        }
    }
    for x in 0..10 {
        synthetic[5 * w + x] = [220, 40, 40];
    }
    validate_content(case, &synthetic)
        .expect("synthetic green meadow with red moons should satisfy the guard");
}

#[test]
fn golden_diff_tolerances_and_error_report_are_honest() {
    let case = case_by_name("reference_full");
    let path = Path::new("synthetic.png");
    let n = (case.width as usize) * (case.height as usize);
    let base = vec![[40u8, 90, 50]; n];

    compare_pixels(case, path, &base, &base).expect("identical frames must pass");

    // Uniform +1 drift: mean 1.0 <= 1.5, max 1 <= 48, no pixel > 12 -> pass.
    let drifted: Vec<[u8; 3]> = base
        .iter()
        .map(|p| [p[0] + 1, p[1] + 1, p[2] + 1])
        .collect();
    compare_pixels(case, path, &base, &drifted).expect("uniform +1 drift should be tolerated");

    // Uniform +2 drift: mean 2.0 > 1.5 -> fail with useful stats.
    let over_mean: Vec<[u8; 3]> = base
        .iter()
        .map(|p| [p[0] + 2, p[1] + 2, p[2] + 2])
        .collect();
    let err = compare_pixels(case, path, &base, &over_mean)
        .expect_err("mean diff 2.0 exceeds 1.5 and must fail");
    for needle in [
        "mean_abs=",
        "p99_abs=",
        "p99_pixel_max=",
        "max_diff=",
        "pixels_with_channel_diff>12=",
        "worst pixel",
    ] {
        assert!(
            err.contains(needle),
            "failure report missing {needle:?}: {err}"
        );
    }

    // >1% of pixels with a channel diff of 20, while mean stays tiny and max
    // is below 48: the count criterion alone must trigger a failure.
    let mut noisy = base.clone();
    let k = n * 11 / 1000; // 1.1%
    assert!(k * 100 > n);
    for px in noisy.iter_mut().take(k) {
        px[2] += 20;
    }
    let err = compare_pixels(case, path, &base, &noisy)
        .expect_err("1.1% of pixels differing by >12 must fail");
    assert!(err.contains("limit 1.0%"), "unexpected report: {err}");

    // Exactly 1% over-threshold pixels is at the boundary (the rule is >1%).
    let mut borderline = base.clone();
    let k = n / 100;
    assert_eq!(k * 100, n);
    for px in borderline.iter_mut().take(k) {
        px[2] += 20;
    }
    compare_pixels(case, path, &base, &borderline)
        .expect("exactly 1% of pixels over 12 is allowed by the >1% rule");

    // One pixel with +60 in a channel: max_diff 60 > 48 must fail even though
    // the mean and count criteria are tiny.
    let mut spike = base.clone();
    spike[0][0] += 60;
    let err = compare_pixels(case, path, &base, &spike)
        .expect_err("max channel diff 60 exceeds 48 and must fail");
    assert!(err.contains("max_diff=60"), "unexpected report: {err}");
}

#[test]
fn golden_reference_early() {
    run_case(case_by_name("reference_early"));
}

#[test]
fn golden_reference_growing() {
    run_case(case_by_name("reference_growing"));
}

#[test]
fn golden_reference_full() {
    run_case(case_by_name("reference_full"));
}

#[test]
fn golden_seed42_full() {
    run_case(case_by_name("seed42_full"));
}

#[test]
fn golden_tempest_full() {
    run_case(case_by_name("tempest_full"));
}

#[test]
fn golden_bloom_full() {
    run_case(case_by_name("bloom_full"));
}

#[test]
fn golden_square_full() {
    run_case(case_by_name("square_full"));
}
