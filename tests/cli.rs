//! End-to-end CLI tests for the headless PNG path, flag validation and config
//! isolation. Every child process gets a private HOME/XDG_CONFIG_HOME and an
//! explicit --config path inside a unique temp directory.

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{TempDir, decode_png, png_header};
use moonmeadow::{Preset, SceneParams, render};

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        Self {
            dir: TempDir::new(name),
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    fn home(&self) -> PathBuf {
        self.path("home")
    }

    fn xdg(&self) -> PathBuf {
        self.path("xdg")
    }

    /// Default (nonexistent) explicit config path for headless runs.
    fn config(&self) -> PathBuf {
        self.path("config.toml")
    }

    fn run(&self, args: &[OsString]) -> Output {
        let home = self.home();
        let xdg = self.xdg();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg).unwrap();
        Command::new(env!("CARGO_BIN_EXE_moonmeadow"))
            .args(args)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &xdg)
            .env("TERM", "xterm-256color")
            .stdin(Stdio::null())
            .output()
            .expect("failed to spawn moonmeadow binary")
    }
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}

fn cmd_args(parts: &[&str], paths: &[(&str, &Path)]) -> Vec<OsString> {
    let mut args: Vec<OsString> = parts.iter().map(|s| OsString::from(*s)).collect();
    for (flag, path) in paths {
        args.push(OsString::from(*flag));
        args.push(path.as_os_str().to_os_string());
    }
    args
}

/// Invoke the binary in headless mode with an explicit --config and --out.
fn render_cmd(sandbox: &Sandbox, extra: &[&str], config: &Path, out: &Path) -> Output {
    let mut args: Vec<OsString> = extra.iter().map(|s| OsString::from(*s)).collect();
    args.push(os("--config"));
    args.push(config.as_os_str().to_os_string());
    args.push(os("--out"));
    args.push(out.as_os_str().to_os_string());
    sandbox.run(&args)
}

fn assert_headless_ok(output: &Output, context: &str) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{context}: expected exit 0, status={:?}, stdout={stdout:?}, stderr={stderr:?}",
        output.status
    );
    assert!(
        output.stdout.is_empty(),
        "{context}: successful headless run must print nothing to stdout, got {stdout:?}"
    );
    assert!(
        output.stderr.is_empty(),
        "{context}: successful headless run must not write stderr, got {stderr:?}"
    );
}

/// Read a CLI PNG and insist on real 8-bit RGB PNG data.
fn read_rgb8(path: &Path, context: &str) -> (u32, u32, Vec<[u8; 3]>) {
    let bytes = fs::read(path)
        .unwrap_or_else(|e| panic!("{context}: failed to read PNG {}: {e}", path.display()));
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{context}: {} does not start with the PNG signature",
        path.display()
    );
    let header = png_header(&bytes)
        .unwrap_or_else(|e| panic!("{context}: bad PNG header in {}: {e}", path.display()));
    assert_eq!(
        header.bit_depth, 8,
        "{context}: PNG must be 8-bit, got {}",
        header.bit_depth
    );
    assert_eq!(
        header.color_type, 2,
        "{context}: PNG must be RGB8 (colour type 2), got colour type {}",
        header.color_type
    );
    let (w, h, pixels) = decode_png(&bytes)
        .unwrap_or_else(|e| panic!("{context}: failed to decode {}: {e}", path.display()));
    assert_eq!(
        (w, h),
        (header.width, header.height),
        "{context}: decoded dimensions disagree with IHDR"
    );
    assert_eq!(
        pixels.len(),
        (w as usize) * (h as usize),
        "{context}: decoded pixel count mismatch"
    );
    (w, h, pixels)
}

fn non_black_count(pixels: &[[u8; 3]]) -> usize {
    pixels.iter().filter(|p| p.iter().any(|c| *c != 0)).count()
}

fn assert_fake_user_dirs_untouched(sandbox: &Sandbox, context: &str) {
    for dir in [sandbox.home(), sandbox.xdg()] {
        if !dir.exists() {
            continue;
        }
        let mut entries: Vec<String> = fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{context}: cannot read {}: {e}", dir.display()))
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        assert!(
            entries.is_empty(),
            "{context}: headless run must not write under fake user dir {}: {entries:?}",
            dir.display()
        );
    }
}

// ---------------------------------------------------------------------------
// Headless PNG rendering
// ---------------------------------------------------------------------------

#[test]
fn headless_defaults_produce_rgb8_png_with_default_width_height() {
    let sb = Sandbox::new("cli_defaults");
    let cfg = sb.config();
    let out = sb.path("default.png");
    let output = render_cmd(&sb, &["--frame", "8.0"], &cfg, &out);
    assert_headless_ok(&output, "default headless run");

    assert!(
        !cfg.exists(),
        "headless run with a missing --config path must not create it"
    );
    assert_fake_user_dirs_untouched(&sb, "default headless run");

    let (w, h, pixels) = read_rgb8(&out, "default headless run");
    // CLI defaults: width = 120 columns, height = 40 rows -> 120 x 80 pixels.
    assert_eq!((w, h), (120, 80), "default headless dimensions");
    assert_eq!(pixels.len(), 120 * 80);
    let lit = non_black_count(&pixels);
    assert!(
        lit * 100 >= pixels.len(),
        "mature default frame should have at least 1% non-black pixels, got {lit}/{}",
        pixels.len()
    );
}

#[test]
fn scale_upscales_by_exact_nearest_neighbour() {
    let sb = Sandbox::new("cli_scale");
    let cfg = sb.config();
    let base_out = sb.path("base.png");
    let scaled_out = sb.path("scaled.png");
    let base_args = [
        "--frame", "8.0", "--width", "13", "--height", "5", "--seed", "1337",
    ];
    let output_base = render_cmd(&sb, &base_args, &cfg, &base_out);
    assert_headless_ok(&output_base, "scale=1");

    let mut scaled_args = base_args.to_vec();
    scaled_args.extend_from_slice(&["--scale", "3"]);
    let output_scaled = render_cmd(&sb, &scaled_args, &cfg, &scaled_out);
    assert_headless_ok(&output_scaled, "scale=3");

    let (bw, bh, base) = read_rgb8(&base_out, "scale=1");
    let (sw, sh, scaled) = read_rgb8(&scaled_out, "scale=3");
    // Scene dims = width x (height*2); output dims multiply both by scale.
    assert_eq!((bw, bh), (13, 10));
    assert_eq!((sw, sh), (13 * 3, 10 * 3));
    assert!(non_black_count(&base) > 0, "base frame should not be empty");

    for y in 0..sh {
        for x in 0..sw {
            let src_x = (x / 3) as usize;
            let src_y = (y / 3) as usize;
            let expected = base[src_y * bw as usize + src_x];
            let actual = scaled[y as usize * sw as usize + x as usize];
            assert_eq!(
                actual, expected,
                "nearest-neighbour mismatch at scaled pixel ({x},{y}) -> source ({src_x},{src_y})"
            );
        }
    }
    assert!(!cfg.exists(), "headless rendering must not create config");
}

#[test]
fn seed_changes_output_and_cli_overrides_config_seed() {
    let sb = Sandbox::new("cli_seed");
    let cfg_missing = sb.config();
    let base_args = ["--frame", "8.0", "--width", "48", "--height", "16"];

    let out_1337 = sb.path("seed1337.png");
    let o = render_cmd(&sb, &base_args, &cfg_missing, &out_1337);
    assert_headless_ok(&o, "seed 1337 default");
    let (w1, h1, p1337) = read_rgb8(&out_1337, "seed 1337");

    let mut args42 = base_args.to_vec();
    args42.extend_from_slice(&["--seed", "42"]);
    let out_42 = sb.path("seed42.png");
    let o = render_cmd(&sb, &args42, &cfg_missing, &out_42);
    assert_headless_ok(&o, "seed 42");
    let (w2, h2, p42) = read_rgb8(&out_42, "seed 42");
    assert_eq!((w1, h1), (48, 32));
    assert_eq!((w2, h2), (48, 32));
    assert_ne!(p1337, p42, "--seed must visibly change the rendered frame");

    // Config seed is honored when no CLI --seed is given.
    let cfg_seed1 = sb.path("seed1.toml");
    fs::write(&cfg_seed1, "seed = 1\n").unwrap();
    let out_cfg = sb.path("cfg-seed1.png");
    let o = render_cmd(&sb, &base_args, &cfg_seed1, &out_cfg);
    assert_headless_ok(&o, "config seed 1");
    let (_, _, p_cfg_seed1) = read_rgb8(&out_cfg, "config seed 1");

    let mut args1 = base_args.to_vec();
    args1.extend_from_slice(&["--seed", "1"]);
    let out_one = sb.path("seed1.png");
    let o = render_cmd(&sb, &args1, &cfg_missing, &out_one);
    assert_headless_ok(&o, "seed 1");
    let (_, _, p1) = read_rgb8(&out_one, "seed 1");
    assert_eq!(
        p_cfg_seed1, p1,
        "config seed = 1 must match CLI --seed 1 with default config"
    );
    assert_ne!(p_cfg_seed1, p1337, "seed 1 vs 1337 must differ");

    // CLI --seed overrides the config seed.
    let out_override = sb.path("override-seed42.png");
    let o = render_cmd(&sb, &args42, &cfg_seed1, &out_override);
    assert_headless_ok(&o, "config seed 1 overridden by --seed 42");
    let (_, _, p_override) = read_rgb8(&out_override, "override seed");
    assert_eq!(
        p_override, p42,
        "CLI --seed 42 must override config seed 1 (same as default config + --seed 42)"
    );
    assert_eq!(
        fs::read_to_string(&cfg_seed1).unwrap(),
        "seed = 1\n",
        "headless run must not modify the config file"
    );
}

#[test]
fn presets_change_output_case_insensitively_and_cli_overrides_config() {
    let sb = Sandbox::new("cli_presets");
    let cfg_missing = sb.config();
    let base_args = [
        "--frame", "8.0", "--width", "64", "--height", "20", "--seed", "1337",
    ];

    let names = ["reference", "breeze", "tempest", "bloom"];
    let mut frames: Vec<(&str, Vec<[u8; 3]>)> = Vec::new();
    for name in names {
        let mut args = base_args.to_vec();
        args.extend_from_slice(&["--preset", name]);
        let out = sb.path(&format!("preset-{name}.png"));
        let o = render_cmd(&sb, &args, &cfg_missing, &out);
        assert_headless_ok(&o, &format!("preset {name}"));
        let (w, h, pixels) = read_rgb8(&out, &format!("preset {name}"));
        assert_eq!((w, h), (64, 40));
        frames.push((name, pixels));
    }
    for i in 0..frames.len() {
        assert!(
            non_black_count(&frames[i].1) > 0,
            "preset {} rendered a completely black frame",
            frames[i].0
        );
        for j in (i + 1)..frames.len() {
            assert_ne!(
                frames[i].1, frames[j].1,
                "--preset {} and --preset {} must render visibly different frames",
                frames[i].0, frames[j].0
            );
        }
    }

    // Case-insensitive preset names.
    let mixed_out = sb.path("preset-mixed.png");
    let mut mixed_args = base_args.to_vec();
    mixed_args.extend_from_slice(&["--preset", "TeMpEsT"]);
    let o = render_cmd(&sb, &mixed_args, &cfg_missing, &mixed_out);
    assert_headless_ok(&o, "mixed-case preset");
    let (_, _, p_mixed) = read_rgb8(&mixed_out, "mixed-case preset");
    let p_tempest = &frames
        .iter()
        .find(|(n, _)| *n == "tempest")
        .expect("tempest frame collected")
        .1;
    assert_eq!(
        &p_mixed, p_tempest,
        "--preset TeMpEsT must equal --preset tempest"
    );

    // Config preset resolves its scene when no [scene] is present.
    let cfg_bloom = sb.path("bloom.toml");
    let cfg_bloom_text = "seed = 1\npreset = \"bloom\"\n";
    fs::write(&cfg_bloom, cfg_bloom_text).unwrap();

    // No CLI --seed here: config seed = 1 must be used.
    let cfg_only_args = ["--frame", "8.0", "--width", "64", "--height", "20"];
    let out_cfg = sb.path("cfg-bloom.png");
    let o = render_cmd(&sb, &cfg_only_args, &cfg_bloom, &out_cfg);
    assert_headless_ok(&o, "config bloom preset");
    let (_, _, p_cfg) = read_rgb8(&out_cfg, "config bloom preset");

    let args_bloom_seed1 = [
        "--frame", "8.0", "--width", "64", "--height", "20", "--preset", "bloom", "--seed", "1",
    ];
    let out_b1 = sb.path("bloom-seed1.png");
    let o = render_cmd(&sb, &args_bloom_seed1, &cfg_missing, &out_b1);
    assert_headless_ok(&o, "default config + bloom + seed 1");
    let (_, _, p_b1) = read_rgb8(&out_b1, "bloom seed 1");
    assert_eq!(
        p_cfg, p_b1,
        "config preset=bloom with no [scene] must render the Bloom preset scene"
    );

    // CLI overrides both config preset and config seed. The result must match
    // a default config with the same CLI overrides (the --seed 1337 tempest
    // frame collected above).
    let mut override_args = base_args.to_vec();
    override_args.extend_from_slice(&["--preset", "tempest"]);
    let out_override = sb.path("override-tempest.png");
    let o = render_cmd(&sb, &override_args, &cfg_bloom, &out_override);
    assert_headless_ok(&o, "CLI overrides config preset/seed");
    let (_, _, p_override) = read_rgb8(&out_override, "override preset");
    assert_eq!(
        &p_override, p_tempest,
        "CLI --preset tempest --seed 1337 must override config preset=bloom seed=1"
    );
    assert_eq!(
        fs::read_to_string(&cfg_bloom).unwrap(),
        cfg_bloom_text,
        "headless run must leave an existing config untouched"
    );
}

#[test]
fn headless_output_matches_library_render_for_preset_and_explicit_scene() {
    let sb = Sandbox::new("cli_library_equiv");
    let cfg_missing = sb.config();

    // Missing config -> defaults; CLI applies preset bloom and dimensions.
    let out = sb.path("bloom.png");
    let args = [
        "--frame", "8.0", "--width", "7", "--height", "5", "--seed", "4242", "--preset", "bloom",
    ];
    let o = render_cmd(&sb, &args, &cfg_missing, &out);
    assert_headless_ok(&o, "bloom CLI render");
    let (w, h, pixels) = read_rgb8(&out, "bloom CLI render");
    assert_eq!((w, h), (7, 10));
    let expected_params = SceneParams {
        width: 7,
        height: 10,
        ..Preset::Bloom.params()
    };
    let expected = render(8.0, 4242, &expected_params);
    assert_eq!(pixels.len(), expected.pixel_count());
    for (i, px) in pixels.iter().enumerate() {
        assert_eq!(
            *px,
            expected.pixels()[i].to_array(),
            "CLI pixel {i} differs from direct render() for preset bloom"
        );
    }

    // Config with an explicit partial [scene] must be used as-is (partial
    // scene fields fall back to SceneParams::default(), not to the preset).
    let cfg_scene = sb.path("scene.toml");
    fs::write(
        &cfg_scene,
        "seed = 77\npreset = \"reference\"\n[scene]\nmoon_size = 1.6\nglow = 0.5\nwind_bias = -0.25\n",
    )
    .unwrap();
    let out_scene = sb.path("scene.png");
    let args_scene = ["--frame", "6.0", "--width", "11", "--height", "6"];
    let o = render_cmd(&sb, &args_scene, &cfg_scene, &out_scene);
    assert_headless_ok(&o, "explicit scene config render");
    let (w, h, pixels) = read_rgb8(&out_scene, "explicit scene config render");
    assert_eq!((w, h), (11, 12));
    let expected_scene_params = SceneParams {
        width: 11,
        height: 12,
        moon_size: 1.6,
        glow: 0.5,
        wind_bias: -0.25,
        ..SceneParams::default()
    };
    let expected = render(6.0, 77, &expected_scene_params);
    assert_eq!(pixels.len(), expected.pixel_count());
    for (i, px) in pixels.iter().enumerate() {
        assert_eq!(
            *px,
            expected.pixels()[i].to_array(),
            "CLI pixel {i} differs from direct render() for explicit [scene] config"
        );
    }
}

#[test]
fn headless_never_touches_config_or_user_directories() {
    let sb = Sandbox::new("cli_isolation");
    let cfg_missing = sb.config();
    let out = sb.path("first.png");
    let o = render_cmd(
        &sb,
        &["--frame", "4.0", "--width", "24", "--height", "8"],
        &cfg_missing,
        &out,
    );
    assert_headless_ok(&o, "missing config headless");
    assert!(
        !cfg_missing.exists(),
        "missing --config path must stay missing"
    );
    assert_fake_user_dirs_untouched(&sb, "missing config headless");

    // Missing config inside a nonexistent directory is still just defaults,
    // and the directory is not created.
    let nested_cfg = sb.path("nested/missing/config.toml");
    let out_nested = sb.path("nested-config.png");
    let o = render_cmd(
        &sb,
        &["--frame", "4.0", "--width", "24", "--height", "8"],
        &nested_cfg,
        &out_nested,
    );
    assert_headless_ok(&o, "nested missing config headless");
    assert!(
        !nested_cfg.exists(),
        "nested missing config must not be created"
    );
    assert!(
        !nested_cfg.parent().unwrap().exists(),
        "headless load of a missing config must not create parent directories"
    );
    assert_fake_user_dirs_untouched(&sb, "nested missing config headless");

    // Existing config is read but never rewritten.
    let cfg_existing = sb.path("existing.toml");
    let text = "seed = 7\npreset = \"breeze\"\nfps = 30\nhud = false\n";
    fs::write(&cfg_existing, text).unwrap();
    let out_existing = sb.path("existing.png");
    let o = render_cmd(
        &sb,
        &["--frame", "4.0", "--width", "24", "--height", "8"],
        &cfg_existing,
        &out_existing,
    );
    assert_headless_ok(&o, "existing config headless");
    assert_eq!(
        fs::read_to_string(&cfg_existing).unwrap(),
        text,
        "headless run must not rewrite an existing config file"
    );
    assert_fake_user_dirs_untouched(&sb, "existing config headless");
}

#[test]
fn no_hud_flag_is_accepted_and_headless_png_is_scene_only() {
    let sb = Sandbox::new("cli_no_hud");
    let cfg = sb.config();
    let base = [
        "--frame", "8.0", "--width", "40", "--height", "12", "--seed", "1337",
    ];

    let out_with_hud_config = sb.path("with-hud.png");
    let o = render_cmd(&sb, &base, &cfg, &out_with_hud_config);
    assert_headless_ok(&o, "default hud config headless");

    let mut no_hud_args = base.to_vec();
    no_hud_args.push("--no-hud");
    let out_no_hud = sb.path("no-hud.png");
    let o = render_cmd(&sb, &no_hud_args, &cfg, &out_no_hud);
    assert_headless_ok(&o, "--no-hud headless");

    let (w1, h1, p1) = read_rgb8(&out_with_hud_config, "default hud config");
    let (w2, h2, p2) = read_rgb8(&out_no_hud, "--no-hud");
    assert_eq!((w1, h1), (40, 24));
    assert_eq!((w2, h2), (40, 24));
    assert_eq!(
        p1, p2,
        "headless PNG should be the pure scene: --no-hud must not change it (HUD is a live overlay)"
    );
}

#[test]
fn minimum_dimensions_and_frame_zero_are_valid() {
    let sb = Sandbox::new("cli_minimums");
    let cfg = sb.config();
    let out = sb.path("tiny.png");
    let o = render_cmd(
        &sb,
        &[
            "--frame", "0", "--width", "1", "--height", "1", "--scale", "1",
        ],
        &cfg,
        &out,
    );
    assert_headless_ok(&o, "minimum dimensions frame 0");
    let (w, h, pixels) = read_rgb8(&out, "minimum dimensions frame 0");
    assert_eq!((w, h), (1, 2));
    assert_eq!(pixels.len(), 2);
    assert!(!cfg.exists());
}

// ---------------------------------------------------------------------------
// Errors, help and version
// ---------------------------------------------------------------------------

#[test]
fn invalid_config_fails_with_nonzero_status_stderr_and_no_output() {
    let sb = Sandbox::new("cli_bad_config");
    let cases = [
        ("malformed.toml", "seed = [\n"),
        ("unknown-preset.toml", "preset = \"nope\"\n"),
    ];
    for (file, text) in cases {
        let cfg = sb.path(file);
        fs::write(&cfg, text).unwrap();
        let before = fs::read(&cfg).unwrap();
        let out = sb.path(&format!("{file}.png"));
        assert!(!out.exists());
        let o = render_cmd(&sb, &["--frame", "8.0"], &cfg, &out);
        let stderr = String::from_utf8_lossy(&o.stderr);
        let stdout = String::from_utf8_lossy(&o.stdout);
        // Deliverable requires a nonzero status; the CLI design classifies
        // config-load failures as startup/usage errors (exit 2).
        match o.status.code() {
            Some(code) if code != 0 => {}
            other => panic!(
                "{file}: invalid config must exit nonzero, got {other:?}; stdout={stdout:?}, stderr={stderr:?}"
            ),
        }
        assert!(
            o.stdout.is_empty(),
            "{file}: error path must not write stdout"
        );
        assert!(
            !stderr.trim().is_empty(),
            "{file}: invalid config must explain the failure on stderr"
        );
        assert!(
            stderr.to_lowercase().contains("config"),
            "{file}: stderr should mention the config problem, got {stderr:?}"
        );
        assert!(
            !out.exists(),
            "{file}: failed render must not create the output PNG"
        );
        assert_eq!(
            fs::read(&cfg).unwrap(),
            before,
            "{file}: invalid config file must not be modified"
        );
    }
    assert!(!sb.config().exists());
}

#[test]
fn output_runtime_error_exits_one_with_stderr() {
    let sb = Sandbox::new("cli_output_error");
    let cfg = sb.config();
    let out_is_dir = sb.path("out-is-a-directory");
    fs::create_dir_all(&out_is_dir).unwrap();
    let o = render_cmd(&sb, &["--frame", "8.0"], &cfg, &out_is_dir);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_eq!(
        o.status.code(),
        Some(1),
        "unwritable output is a runtime error (exit 1), got {:?}; stderr={stderr:?}",
        o.status
    );
    assert!(o.stdout.is_empty(), "runtime error must not write stdout");
    assert!(
        !stderr.trim().is_empty(),
        "runtime error must write a message to stderr"
    );
    assert!(
        !cfg.exists(),
        "failed headless render must not create config"
    );
}

#[test]
fn live_mode_without_terminal_exits_one_with_helpful_stderr() {
    let sb = Sandbox::new("cli_live_no_tty");
    let cfg = sb.config();
    // Sandbox::run pipes stdout/stderr and uses a null stdin, so the binary is
    // not attached to a terminal. It must bail out before entering raw mode.
    let o = sb.run(&cmd_args(&[], &[("--config", &cfg)]));
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_eq!(
        o.status.code(),
        Some(1),
        "live mode without a TTY is a runtime error (exit 1), got {:?}; stdout={stdout:?}, stderr={stderr:?}",
        o.status
    );
    assert!(
        o.stdout.is_empty(),
        "failed live startup must not emit terminal output, got {stdout:?}"
    );
    assert!(
        stderr.to_lowercase().contains("terminal"),
        "stderr should explain that live mode needs a terminal: {stderr:?}"
    );
    assert!(
        !cfg.exists(),
        "failed live startup must not create a config file"
    );
    assert_fake_user_dirs_untouched(&sb, "live mode without tty");
}

#[test]
fn help_and_version_exit_zero_without_touching_config() {
    let sb = Sandbox::new("cli_help");
    let cfg = sb.config();
    // Pass an explicit --config even for help/version so the child can never
    // fall back to any real user config path.
    let help = sb.run(&cmd_args(&["--help"], &[("--config", &cfg)]));
    let help_out = String::from_utf8_lossy(&help.stdout);
    let help_err = String::from_utf8_lossy(&help.stderr);
    assert_eq!(
        help.status.code(),
        Some(0),
        "--help must exit 0, got {:?}; stderr={help_err:?}",
        help.status
    );
    assert!(help.stderr.is_empty(), "--help should not write stderr");
    assert!(
        !help_out.trim().is_empty(),
        "--help must print usage to stdout"
    );
    for flag in [
        "--seed", "--fps", "--preset", "--config", "--frame", "--out", "--width", "--height",
        "--scale", "--no-hud",
    ] {
        assert!(
            help_out.contains(flag),
            "--help output should document {flag}, got:\n{help_out}"
        );
    }
    assert!(!sb.config().exists());
    assert_fake_user_dirs_untouched(&sb, "--help");

    let version = sb.run(&cmd_args(&["--version"], &[("--config", &cfg)]));
    let ver_out = String::from_utf8_lossy(&version.stdout);
    let ver_err = String::from_utf8_lossy(&version.stderr);
    assert_eq!(
        version.status.code(),
        Some(0),
        "--version must exit 0, got {:?}; stderr={ver_err:?}",
        version.status
    );
    assert!(
        version.stderr.is_empty(),
        "--version should not write stderr"
    );
    assert!(
        ver_out.contains(env!("CARGO_PKG_VERSION")),
        "--version output should contain package version {}, got {ver_out:?}",
        env!("CARGO_PKG_VERSION")
    );
    assert!(
        ver_out.to_lowercase().contains("moonmeadow"),
        "--version output should name moonmeadow, got {ver_out:?}"
    );
    assert!(!sb.config().exists());
    assert_fake_user_dirs_untouched(&sb, "--version");
}

#[test]
fn usage_errors_exit_two_with_clear_stderr_and_no_side_effects() {
    let sb = Sandbox::new("cli_usage");
    let cfg = sb.config();
    let mut cases: Vec<(&str, Vec<OsString>, &str, Option<PathBuf>)> = Vec::new();

    // --frame without --out
    cases.push((
        "frame-without-out",
        cmd_args(&["--frame", "1.0"], &[("--config", &cfg)]),
        "out",
        None,
    ));

    // --out without --frame
    let out_no_frame = sb.path("usage-out-without-frame.png");
    cases.push((
        "out-without-frame",
        cmd_args(&[], &[("--out", &out_no_frame), ("--config", &cfg)]),
        "frame",
        Some(out_no_frame.clone()),
    ));

    // --width / --height / --scale without --frame
    cases.push((
        "width-without-frame",
        cmd_args(&["--width", "80"], &[("--config", &cfg)]),
        "frame",
        None,
    ));
    cases.push((
        "height-without-frame",
        cmd_args(&["--height", "24"], &[("--config", &cfg)]),
        "frame",
        None,
    ));
    cases.push((
        "scale-without-frame",
        cmd_args(&["--scale", "2"], &[("--config", &cfg)]),
        "frame",
        None,
    ));
    let out_scale_no_frame = sb.path("usage-out-scale-without-frame.png");
    cases.push((
        "out-and-scale-without-frame",
        cmd_args(
            &["--scale", "2"],
            &[("--out", &out_scale_no_frame), ("--config", &cfg)],
        ),
        "frame",
        Some(out_scale_no_frame.clone()),
    ));

    // --frame flag with invalid values (no separate "--frame 1.0" base).
    for (name, frame_arg, keyword) in [
        ("frame-negative", "--frame=-1", "frame"),
        ("frame-nan", "--frame=NaN", "frame"),
        ("frame-infinite", "--frame=inf", "frame"),
    ] {
        let out = sb.path(&format!("usage-{name}.png"));
        cases.push((
            name,
            cmd_args(&[frame_arg], &[("--out", &out), ("--config", &cfg)]),
            keyword,
            Some(out.clone()),
        ));
    }

    // Standard render base + one bad option.
    let bad_options: &[(&str, &[&str], &str)] = &[
        ("preset-nope", &["--preset", "nope"], "preset"),
        ("fps-zero", &["--fps", "0"], "fps"),
        ("fps-too-high", &["--fps", "1000"], "fps"),
        ("fps-below-min", &["--fps", "4"], "fps"),
        ("fps-above-max", &["--fps", "241"], "fps"),
        ("width-zero", &["--width", "0"], "width"),
        ("width-too-large", &["--width", "1025"], "width"),
        ("height-zero", &["--height", "0"], "height"),
        ("height-too-large", &["--height", "513"], "height"),
        ("scale-zero", &["--scale", "0"], "scale"),
        ("scale-too-large", &["--scale", "17"], "scale"),
        ("seed-not-number", &["--seed", "abc"], "seed"),
    ];
    for (name, bad, keyword) in bad_options {
        let out = sb.path(&format!("usage-{name}.png"));
        let mut parts: Vec<&str> = vec!["--frame", "1.0"];
        parts.extend_from_slice(bad);
        cases.push((
            name,
            cmd_args(&parts, &[("--out", &out), ("--config", &cfg)]),
            keyword,
            Some(out.clone()),
        ));
    }

    let mut failures = Vec::new();
    for (name, args, keyword, out) in cases {
        if let Some(path) = &out
            && path.exists()
        {
            failures.push(format!("{name}: test setup left {}", path.display()));
            continue;
        }
        let o = sb.run(&args);
        let stdout = String::from_utf8_lossy(&o.stdout);
        let stderr = String::from_utf8_lossy(&o.stderr);
        if o.status.code() != Some(2) {
            failures.push(format!(
                "{name}: expected exit code 2, got {:?} (stdout={stdout:?}, stderr={stderr:?})",
                o.status
            ));
        }
        if !o.stdout.is_empty() {
            failures.push(format!(
                "{name}: usage errors must write only to stderr, got stdout={stdout:?}"
            ));
        }
        if stderr.trim().is_empty() {
            failures.push(format!("{name}: expected a clear message on stderr"));
        } else if !stderr.to_lowercase().contains(keyword) {
            failures.push(format!(
                "{name}: stderr should mention {keyword:?}, got {stderr:?}"
            ));
        }
        if let Some(path) = &out
            && path.exists()
        {
            failures.push(format!(
                "{name}: usage error must not create output {}",
                path.display()
            ));
        }
        if cfg.exists() {
            failures.push(format!("{name}: usage error must not create config"));
        }
    }
    assert!(
        failures.is_empty(),
        "usage-error contract failures ({} cases):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_fake_user_dirs_untouched(&sb, "usage errors");
}
