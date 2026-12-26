# moonmeadow

A procedural night meadow living in your terminal: a pure black sky, two
glowing red crescent moons, and a perspective field of bioluminescent grass
that grows from tiny shoots, bends in travelling wind waves and shimmers as a
pool of light sweeps across it.

Built in Rust as a full-screen live TUI in the spirit of `cmatrix` / `btop`:
24-bit truecolor, Unicode half-blocks, differential synchronized updates, a
`btop`-style settings overlay, presets and a headless PNG renderer.

![moonmeadow preview](docs/preview.png)

## Features

- **Procedural scene, deterministic in `(t, seed, params)`** — black void,
  two clean saturated-red crescents (`)` shape, no halo ring, aspect-invariant
  placement), rolling horizon and a lush three-layer meadow: dense curved
  grass blades with feathery plumes, wind gusts, a drifting pool of light,
  elongated glints along blades and bloom. No round particles or sprites —
  every sparkle is light on the grass itself.
- **Growth is the main animation** — the field sprouts from the soil in a
  wave, matures in about 6 seconds (scaled by `growth_speed`), then keeps
  swaying, glinting and pulsing indefinitely.
- **Fast terminal output** — each cell packs two vertical pixels into a
  `▀`/`█` glyph; only changed cells are re-emitted, wrapped in synchronized
  update markers (`DEC 2026`) so there is no tearing or flicker.
- **Live controls** — `space` pause, `g` regrow, `r` new seed, `s` settings
  overlay with sliders and presets, `?` help, `w` save config.
- **Headless PNG mode** for tests, wallpapers, previews and visual checks.
- **Minimal dependencies** — `crossterm`, `serde`, `toml`, `clap`, `png`. No
  `ratatui`, no async runtime, no image/GPU stack at runtime.

## Requirements

- Rust **1.99+** (edition 2024).
- A Unix terminal with 24-bit truecolor and Unicode half-block support; the
  live UI has been tested in **foot** on **niri** (Wayland). Any modern
  truecolor terminal (kitty, alacritty, wezterm, ghostty, foot, …) should work.
- For meaningful images use at least ~100×30 cells; the layout degrades
  gracefully down to tiny viewports.

## Build & run

```sh
cargo run --release
# or
cargo build --release && ./target/release/moonmeadow
```

`[profile.dev] opt-level = 2` keeps debug builds responsive too.

```sh
./target/release/moonmeadow --preset tempest --seed 42
```

## Controls

| Key | Action |
| --- | --- |
| `q` / `Ctrl+C` | Quit (terminal, cursor and raw mode are restored) |
| `Space` | Pause / resume animation time |
| `g` | Regrow from sprouts (local time `t = 0`; pause state preserved) |
| `r` | New seed (next deterministic seed; local time kept) |
| `s` | Toggle settings overlay |
| `?` / `h` | Toggle help overlay |
| `Esc` | Close overlay |
| `w` (in settings) | Save current settings to `config.toml` |

### Settings overlay

`btop`-inspired dark panel with a preset selector, sliders and a HUD toggle:

- `Up`/`Down` (or `k`/`j`) — move selection
- `Left`/`Right` (or `h`/`l`) — adjust value; `Shift` = coarse step (5×)
- `Enter` — toggle the HUD row
- `w` — save config (status shown in the panel footer)
- `s` / `?` / `Esc` — close (or switch between settings and help)

Editable params: `moon_size`, `moon_glow`, `density`, `grass_height`,
`growth_speed`, `wind_sway`, `wind_speed`, `wind_bias`, `glow`, `bloom`,
`light_pool`, plus `hud`. Editing a slider switches the preset label to
`custom`.

### Presets

| Preset | Character |
| --- | --- |
| `reference` | Default look matched to the reference clip: balanced growth, wind and glow |
| `breeze` | Gentle wind, slower growth (`growth_speed = 0.75`), soft light pool |
| `tempest` | Strong fast gusts (`wind_sway = 1.95`, `wind_speed = 1.9`), faster growth, stronger light sweep |
| `bloom` | Bigger, brighter moons, heavy bioluminescent glow and bloom |

Preset names are case-insensitive on the CLI; in `config.toml` (and when
resolving presets internally) `default` is also accepted as an alias for
`reference`.

## Configuration

Default path: `$XDG_CONFIG_HOME/moonmeadow/config.toml`, falling back to
`~/.config/moonmeadow/config.toml` (`--config <PATH>` overrides it). A missing
file means defaults. Partial TOML is fine — omitted keys fall back to
defaults. If the `[scene]` table is absent, `preset = "..."` supplies the
scene values; when `[scene]` is present its values win and `preset` is just
the label shown in the UI (`"custom"` after manual edits).

```toml
preset = "reference"   # reference | breeze | tempest | bloom | custom
seed = 1337
fps = 60               # 5..=240
hud = true

[scene]
width = 160            # set by the terminal in live mode; used by render()
height = 80
moon_size = 1.0
moon_glow = 1.0
density = 1.0
grass_height = 1.0
growth_speed = 1.0
wind_sway = 1.0
wind_speed = 1.0
wind_bias = 0.3
glow = 1.0
bloom = 1.0
light_pool = 1.0
```

Precedence for a live session: built-in defaults → `config.toml` → CLI flags
(`--preset` applies on top of the loaded scene; `--seed`, `--fps`, `--no-hud`
override). Headless `--frame` mode never reads or writes your terminal state
and never saves config; it only reads the config file (if present) plus CLI
overrides. `w` in the settings overlay writes seed, fps, HUD flag, preset
label and the full `[scene]` table.

## Headless PNG mode

```sh
./target/release/moonmeadow --frame 8.0 --out frame.png \
    --width 160 --height 45 --seed 1337
```

- `--frame <SECONDS>` renders one frame at local time `t` and writes an RGB8
  PNG to `--out` (required). No terminal is initialised.
- `--width <COLS>` (1..=1024, default 120) and `--height <ROWS>` (1..=512,
  default 40) size the simulated terminal in cells; the PNG is
  `width × (height * 2)` pixels (one pixel row pair per cell row).
- `--scale <N>` (1..=16) nearest-neighbour upscales the PNG for viewing.
- `--seed`, `--preset`, `--config` work as in live mode. `--no-hud` is accepted
  (HUD is a terminal-cell overlay and never appears in scene PNGs).
- Usage errors (missing `--out`, bad ranges, invalid preset, malformed config)
  exit with code 2 and a message on stderr; runtime I/O errors exit 1.
  Successful headless runs print nothing.

Examples:

```sh
# Sprout stage and mature meadow
./target/release/moonmeadow --frame 0.5 --out sprout.png --width 240 --height 66 --scale 3
./target/release/moonmeadow --frame 8.0 --out mature.png --width 240 --height 66 --scale 3

# Same seed, different preset
./target/release/moonmeadow --frame 8.0 --preset tempest --out tempest.png
```

## CLI reference

```text
moonmeadow [OPTIONS]

  --seed <U64>          Scene seed (overrides config)
  --fps <5..=240>       Target live frame rate (overrides config)
  --preset <NAME>       reference | breeze | tempest | bloom
  --config <PATH>       Config file path
  --frame <SECONDS>     Headless: render one frame at time t (finite, >= 0)
  --out <PATH>          Headless: output PNG path (requires --frame)
  --width <1..=1024>    Headless: columns (default 120, requires --frame)
  --height <1..=512>    Headless: terminal rows (default 40, requires --frame)
  --scale <1..=16>      Headless: integer PNG upscale (default 1, requires --frame)
  --no-hud              Hide the bottom HUD bar for this session
  -h, --help            Print help
  -V, --version         Print version
```

## Scene & rendering pipeline

- `src/frame.rs` — `Rgb` + row-major RGB8 `Frame`.
- `src/params.rs` — `SceneParams` with range constants, normalization and
  presets (`Preset`).
- `src/scene/**` — pure deterministic renderer:
  - seeded SplitMix64 PRNG + integer hash/value noise (no global state, no
    clock);
  - crisp crescent SDFs (outer disc minus an offset cut-out disc, flat
    saturated red, analytic AA, tight crescent-hugging rim glow scaled by
    `moon_glow`, no disc/ring artifact) placed relative to the frame centre
    by height so the pair keeps its gap at any aspect ratio;
  - rolling horizon, dark-green turf and ridge haze, three layers of
    perspective grass (fringe, understory, long swept main blades with
    feathery plumes) with wind-bent polyline splats, and purely elongated
    glints along blades inside the travelling ~1.9 s light pool;
  - stagger-eased growth: each blade has a delay and duration, plumes and
    glints emerge with maturity, `growth_coverage(t, params)` is the
    closed-form mean growth used by tests and reaches 1.0 at maturity
    (~6 s / `growth_speed`);
  - 2× supersampled linear-light float accumulation → resolve → separable
    bloom → filmic tonemap → sRGB 8-bit + hash dither.
- `src/term/encoder.rs` — `frame_to_cells` (2 pixel rows per cell; equal
  pixels collapse to `█`) and `DiffEncoder`: row-major diff against the
  previous cell grid, synchronized update markers `ESC[?2026h…l`, cursor moves
  only on gaps, 24-bit SGR only for changed attributes. An unchanged frame
  emits zero bytes.
- `src/term/session.rs` — `TerminalGuard`: raw mode, alternate screen, hidden
  cursor, panic hook that restores the terminal before printing, idempotent
  `Drop`/`restore`.
- `src/config.rs` — TOML config load/save/merge/presets.
- `src/ui/**` — cell-level overlays (settings, help, HUD) drawn on top of the
  half-block grid; single-width glyphs only, clipped to any viewport.
- `src/app.rs` — pure state machine (keys, timing, resize, save) + thin
  crossterm event loop; `src/main.rs` — clap CLI, PNG headless mode, live
  startup.

Determinism contract: the same `(t, seed, params)` always yields the same
`Frame` on a given build. Golden PNG tests allow a small tolerance to absorb
cross-platform float drift.

## Development

```sh
cargo test                 # unit + integration tests (golden fixtures included)
cargo test --release       # same, optimized
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo bench                # frame + live encode path timings
cargo test --release --test perf -- --ignored --nocapture   # perf smoke
UPDATE_GOLDEN=1 cargo test --test golden                    # re-bless fixtures
```

Test coverage highlights:

- `tests/encoder.rs` — strict ANSI screen emulator reconstructs full frames
  from emitted bytes, verifies diff minimality, cursor/attribute discipline,
  resize/reset and no-op encodes.
- `tests/determinism.rs` — purity, seed/time/param sensitivity, all 11 visual
  params, presets, non-finite param sanitisation, odd/zero/capped dimensions,
  parallel renders.
- `tests/growth.rs` — coverage monotonicity/saturation, `growth_speed`
  scaling, frame-level green energy growth (sprouts → growing → mature) and
  continuing motion after maturity.
- `tests/config.rs`, `tests/cli.rs`, `tests/golden.rs` — config semantics,
  CLI/exit codes/headless PNG, seven golden PNG frames (growth stages, seeds,
  presets, square aspect) with tolerance and black/blank-image guards.
- `tests/aspect.rs` — independent moon-pair layout check over six aspect
  ratios (two distinct crescents, visible gap, height-anchored centres).
- `tests/perf.rs`, `benches/render.rs` — release frame timing.

### Performance

Measured on the development machine (release, single thread, full frame
including bloom/tonemap; numbers from `cargo bench`, which varies with machine
load):

| Frame (pixels) | Typical terminal | Mean render |
| --- | --- | --- |
| 120×72 | 120×36 cells | 2.2–3.4 ms (≈290–460 fps) |
| 160×80 | 160×40 cells | 3.1–4.7 ms (≈210–320 fps) |
| 240×120 | 240×60 cells | 6.2–9.1 ms (≈110–160 fps) |
| 320×160 | 320×80 cells | 10.7–14.8 ms (≈67–93 fps) |

The live loop targets 30–60 fps by default (`--fps`, default 60), so frame
time is comfortably below budget even on large terminals; the full live path
(render + half-block conversion + diff encode) measures ≈3.2 ms/frame at
160×80 and ≈6.4 ms/frame at 240×120, emitting ≈16–36 KB/frame of ANSI while
grass and light are moving (unchanged frames emit zero bytes). The ignored
release perf test (`cargo test --release --test perf -- --ignored --nocapture`)
reports ≈4.2 ms median at 160×80 (≈240 fps).

### Project agents

`.opencode/agents/` contains the three project subagents used to build the
repo: `scene.md` (scene renderer), `terminal.md` (terminal/UI/CLI/config) and
`verifier.md` (tests, golden fixtures, benchmarks, review).

## Notes & limitations

- Truecolor and single-width Unicode block/box glyphs are assumed; terminals
  with double-width ambiguous characters may misalign overlays. Overlays avoid
  emoji/CJK/combining glyphs.
- The HUD and overlays are cell-level; headless PNG output is the pure scene.
- Pausing freezes local animation time (and therefore growth and wind), while
  terminal redraws still react to input, resize and overlays.
- `g` restarts growth at `t = 0`; pressing `g` while paused shows the freshly
  planted frame until resumed.
- Live mode requires stdin and stdout to be terminals; in scripts use
  `--frame … --out …`.
