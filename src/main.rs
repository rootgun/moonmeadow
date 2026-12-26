//! moonmeadow — procedural live terminal animation and headless PNG renderer.

use std::io::{BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};

use moonmeadow::Frame;
use moonmeadow::app::{self, App};
use moonmeadow::config::{Config, MAX_FPS, MIN_FPS};
use moonmeadow::params::Preset;
use moonmeadow::term::TerminalGuard;

/// Procedural live terminal animation: twin red crescent moons over a
/// wind-blown, glowing night meadow.
#[derive(Debug, Parser)]
#[command(name = "moonmeadow", version, about, long_about = None)]
struct Cli {
    /// Scene seed (overrides config)
    #[arg(long, value_name = "U64")]
    seed: Option<u64>,

    /// Target frames per second (5..=240, overrides config)
    #[arg(
        long,
        value_name = "FPS",
        value_parser = clap::value_parser!(u32).range(MIN_FPS as i64..=MAX_FPS as i64)
    )]
    fps: Option<u32>,

    /// Preset: reference, breeze, tempest or bloom (case-insensitive)
    #[arg(long, value_name = "NAME", value_parser = parse_preset)]
    preset: Option<Preset>,

    /// Config file to load (default: $XDG_CONFIG_HOME/moonmeadow/config.toml)
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Headless mode: render one frame at local time SECONDS to --out
    #[arg(
        long,
        value_name = "SECONDS",
        value_parser = parse_frame_time,
        requires = "out"
    )]
    frame: Option<f32>,

    /// Headless PNG output path (requires --frame)
    #[arg(long, value_name = "PATH", requires = "frame")]
    out: Option<PathBuf>,

    /// Headless frame width in terminal columns, 1..=1024 (default 120)
    #[arg(
        long,
        value_name = "COLS",
        value_parser = clap::value_parser!(u16).range(1..=1024),
        requires = "frame"
    )]
    width: Option<u16>,

    /// Headless frame height in terminal rows, 1..=512 (default 40)
    #[arg(
        long,
        value_name = "ROWS",
        value_parser = clap::value_parser!(u16).range(1..=512),
        requires = "frame"
    )]
    height: Option<u16>,

    /// Integer nearest-neighbour upscale of the headless PNG, 1..=16 (default 1)
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u8).range(1..=16),
        requires = "frame"
    )]
    scale: Option<u8>,

    /// Hide the bottom HUD bar for this session (not persisted)
    #[arg(long)]
    no_hud: bool,
}

fn parse_frame_time(raw: &str) -> Result<f32, String> {
    let seconds: f32 = raw
        .trim()
        .parse()
        .map_err(|_| format!("invalid seconds {raw:?}: expected a number"))?;
    if !seconds.is_finite() {
        return Err(format!("invalid seconds {raw:?}: must be finite"));
    }
    if seconds < 0.0 {
        return Err(format!("invalid seconds {raw:?}: must be >= 0"));
    }
    Ok(seconds)
}

fn parse_preset(raw: &str) -> Result<Preset, String> {
    let trimmed = raw.trim();
    Preset::ALL
        .iter()
        .copied()
        .find(|preset| preset.name().eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| {
            format!("invalid preset {raw:?}: expected reference, breeze, tempest or bloom")
        })
}

/// Print `moonmeadow: <message>` to stderr and exit with `code`.
fn fail(code: i32, message: &str) -> ! {
    eprintln!("moonmeadow: {message}");
    std::process::exit(code);
}

/// Write `frame` as an RGB8 PNG, upscaled by an integer nearest-neighbour
/// factor. Rows are streamed so even the largest allowed output stays small in
/// memory.
fn write_png(path: &Path, frame: &Frame, scale: u32) -> Result<(), String> {
    let Some(width) = frame.width().checked_mul(scale).filter(|w| *w > 0) else {
        return Err("cannot encode a PNG with zero or overflowing width".to_string());
    };
    let Some(height) = frame.height().checked_mul(scale).filter(|h| *h > 0) else {
        return Err("cannot encode a PNG with zero or overflowing height".to_string());
    };

    let file = std::fs::File::create(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("PNG header error: {e}"))?;

    {
        let mut stream = writer
            .stream_writer()
            .map_err(|e| format!("PNG stream error: {e}"))?;
        let scale_usize = scale as usize;
        let src_width = frame.width() as usize;
        let mut row = Vec::with_capacity(src_width * scale_usize * 3);
        for y in 0..frame.height() {
            row.clear();
            for px in frame.row(y) {
                for _ in 0..scale_usize {
                    row.push(px.r);
                    row.push(px.g);
                    row.push(px.b);
                }
            }
            for _ in 0..scale_usize {
                stream
                    .write_all(&row)
                    .map_err(|e| format!("PNG write error: {e}"))?;
            }
        }
        stream
            .finish()
            .map_err(|e| format!("PNG finish error: {e}"))?;
    }
    writer
        .finish()
        .map_err(|e| format!("PNG finalize error: {e}"))?;
    Ok(())
}

fn main() {
    let cli = Cli::parse();

    // Combination rules. clap's `requires` already exits 2 with a clear
    // message; these checks are a belt-and-braces guard.
    if cli.frame.is_none() {
        if cli.out.is_some() || cli.width.is_some() || cli.height.is_some() || cli.scale.is_some() {
            Cli::command()
                .error(
                    ErrorKind::MissingRequiredArgument,
                    "--out, --width, --height and --scale require --frame <SECONDS>",
                )
                .exit();
        }
    } else if cli.out.is_none() {
        Cli::command()
            .error(
                ErrorKind::MissingRequiredArgument,
                "--frame requires --out <PATH>",
            )
            .exit();
    }

    // 1. Config path + load.
    let config_path = cli.config.clone().unwrap_or_else(Config::path);
    let mut config = match Config::load(&config_path) {
        Ok(cfg) => cfg,
        Err(err) => fail(2, &err.to_string()),
    };

    // 2. CLI overrides.
    if let Some(preset) = cli.preset {
        preset.apply(&mut config.scene);
        config.preset = preset.name().to_string();
    }
    if let Some(seed) = cli.seed {
        config.seed = seed;
    }
    if let Some(fps) = cli.fps {
        config.fps = fps;
    }
    if cli.no_hud {
        config.hud = false;
    }
    config.normalize();

    // 3. Headless mode: never touches terminal modes, stdin or the config file.
    if let Some(frame_t) = cli.frame {
        let Some(out) = cli.out.as_deref() else {
            fail(2, "--frame requires --out <PATH>");
        };
        let width = cli.width.unwrap_or(120) as u32;
        let rows = cli.height.unwrap_or(40) as u32;
        let scale = cli.scale.unwrap_or(1) as u32;

        config.scene.width = width;
        config.scene.height = rows * 2;
        config.scene.normalize();

        let frame = moonmeadow::render(frame_t, config.seed, &config.scene);
        if let Err(message) = write_png(out, &frame, scale) {
            fail(1, &message);
        }
        return;
    }

    // 4. Live mode.
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        fail(
            1,
            "live mode needs a terminal (use --frame <t> --out <file.png> for headless rendering)",
        );
    }
    let (raw_cols, raw_rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let cols = if raw_cols == 0 { 80 } else { raw_cols };
    let rows = if raw_rows == 0 { 24 } else { raw_rows };
    config.scene.width = cols as u32;
    config.scene.height = rows as u32 * 2;
    config.normalize();

    let guard = match TerminalGuard::enter() {
        Ok(guard) => guard,
        Err(err) => fail(1, &format!("failed to initialize terminal: {err}")),
    };
    let app = App::new(&config, config_path, cols, rows);
    let result = app::run(app);
    drop(guard);
    if let Err(err) = result {
        fail(1, &format!("terminal error: {err}"));
    }
}
