<div align="center">

# moonmeadow

**A liminal night meadow living in your terminal.**

Twin red crescents over a black void. Beneath them, a dense field of
bioluminescent grass grows from bare soil, then sways forever as wind waves
comb the whole meadow in one direction.

[![CI](https://github.com/rootgun/moonmeadow/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/rootgun/moonmeadow/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-9dff5a.svg)](LICENSE)
[![Rust 1.99+](https://img.shields.io/badge/rust-1.99%2B-orange.svg)](https://www.rust-lang.org)
[![Platform: Linux](https://img.shields.io/badge/platform-Linux-2ea44f.svg)](#requirements)

<img src="docs/demo.gif" alt="moonmeadow — growth and wind animation" width="840">

<sub>Captured with <code>moonmeadow</code> at 160×42 cells · <a href="docs/preview.png">static preview</a></sub>

</div>

---

**moonmeadow** is a procedural, full-screen terminal animation written in Rust
— like `cmatrix` for a quiet, slightly uncanny meadow. There is no browser, GPU
or image stack at runtime: just a pure deterministic scene renderer, Unicode
half-blocks and differential ANSI output.

It is built around one rule: every frame is a pure function of
`(time, seed, params)`. The same inputs always produce the same pixels, whether
they are streamed to a terminal at 60 fps or rendered headlessly to a PNG.

`[Quick start](#quick-start) · [Controls](#controls) · [Presets](#presets) · [Configuration](#configuration) · [CLI](#cli) · [How it works](#how-it-works) · [Performance](#performance) · [Development](#development)`

## Highlights

- **A living, liminal scene.** Pure black sky, two clean saturated-red
  crescents `)` with no halo ring, and a field of luminous grass that grows
  from sprouts to a dense wind-combed carpet with feathery plumes and
  razor-thin glints. No round particles, no sprites — every sparkle is light on
  the grass itself.
- **Wind you can see.** The whole field leans and bends in one direction while
  coherent gusts travel across it in waves, driving blades, plumes, glints and
  the bright pool of light together.
- **Growth is the main animation.** A growth wave spreads from bare soil to a
  mature meadow in ~6 seconds (`growth_speed`), then the meadow sways, glints
  and breathes indefinitely.
- **Terminal-native rendering.** Each cell packs two vertical pixels into
  `▀`/`█`; only changed cells are re-emitted, wrapped in synchronized-update
  markers (`DEC 2026`) so there is no tearing or flicker. Unchanged frames emit
  zero bytes.
- **Built for 60 fps.** Deadline-paced live loop, zero-allocation terminal
  pipeline and a renderer that stays well inside the 16.6 ms frame budget on
  normal and large terminal frames — including with the settings overlay open.
- **Minimal dependencies.** `crossterm`, `serde`, `toml`, `clap`, `png`. No
  `ratatui`, no async runtime, no image or GPU stack.

## Quick start

```sh
cargo install --git https://github.com/rootgun/moonmeadow.git --locked
moonmeadow
```

That's it — `moonmeadow` with no arguments starts the live animation, just like
`cmatrix`. Press `q` to leave; the terminal is always restored.

From a local clone:

```sh
cargo install --path . --locked
moonmeadow
```

If `~/.cargo/bin` is not on your `PATH`, install to a directory that is (for
example `--root ~/.local` puts the binary in `~/.local/bin`), or simply run
`cargo run --release` inside the repository.

### Requirements

- A Unix terminal emulator with 24-bit truecolor, Unicode half-blocks (`▀`,
  `█`) and synchronized updates. Tested in **foot** on **niri** (Wayland);
  kitty, alacritty, wezterm and ghostty should work as well.
- **Rust 1.99+** (edition 2024) to build or install. The result is a single
  native executable with no runtime assets.
- Use at least ~100×30 cells for a comfortable image; the layout and overlays
  degrade gracefully down to tiny viewports.

## Controls

| Key | Action |
| --- | --- |
| `q` / `Ctrl+C` | Quit (raw mode, cursor and alternate screen are restored) |
| `Space` | Pause / resume animation time |
| `g` | Regrow from sprouts (`t = 0`, pause state preserved) |
| `r` | New seed (deterministic next seed, local time kept) |
| `s` | Toggle the settings overlay |
| `?` / `h` | Toggle the help overlay |
| `Esc` | Close the open overlay |
| `w` | Save the current settings to `config.toml` (settings overlay) |

### Settings overlay

A `btop`-inspired dark panel with a preset selector, sliders and a HUD toggle.

| Key | Action |
| --- | --- |
| `↑` / `↓` (or `k` / `j`) | Move selection |
| `←` / `→` (or `h` / `l`) | Adjust the selected preset/slider (`Shift` = coarse 5× step) |
| `Enter` | Toggle the HUD row |
| `w` | Save config (status shown in the panel footer) |
| `s` / `?` / `Esc` | Close, or switch between settings and help |

Editable parameters: `moon_size`, `moon_glow`, `density`, `grass_height`,
`growth_speed`, `wind_sway`, `wind_speed`, `wind_bias`, `glow`, `bloom`,
`light_pool`, plus `hud`. Editing a slider switches the preset label to
`custom`; changes apply to the very next frame, including while a key is held.

## Presets

| Preset | Character |
| --- | --- |
| `reference` | Default look: field combed right/up-right, balanced growth, sweeping light band |
| `breeze` | Gentler, slower wind and growth (`growth_speed = 0.75`), soft light pool |
| `tempest` | Strong storm gusts, deep bends in the swaths, faster growth |
| `bloom` | Bigger, brighter moons, heavier bioluminescent glow and bloom |

Preset names are case-insensitive on the CLI. In `config.toml` (and when
resolving presets internally) `default` is accepted as an alias for
`reference`.

## Configuration

Default path: `$XDG_CONFIG_HOME/moonmeadow/config.toml`, falling back to
`~/.config/moonmeadow/config.toml`; `--config <PATH>` overrides it. A missing
file means defaults, and partial TOML is fine — every omitted key falls back
to its default.

If the `[scene]` table is absent, `preset = "..."` supplies the scene values.
When `[scene]` is present its values win and `preset` is just the label shown
in the UI (`custom` after manual edits). `w` in the settings overlay writes the
current config back.

```toml
preset = "reference"   # reference | breeze | tempest | bloom | custom
seed = 1337
fps = 60               # 5..=240
hud = true

[scene]
width = 160            # frame pixels; set from the terminal in live mode
height = 80            # = 2 × terminal rows
moon_size = 1.0
moon_glow = 1.0
density = 1.0
grass_height = 1.0
growth_speed = 1.0
wind_sway = 1.0
wind_speed = 1.0
wind_bias = 0.3        # -1..=1; sign sets the wind direction (default: right)
glow = 1.0
bloom = 1.0
light_pool = 1.0
```

<details>
<summary><b>Parameter ranges</b></summary>

| Parameter | Range | Meaning |
| --- | --- | --- |
| `moon_size` | 0.4–2.0 | Scale of both crescent moons |
| `moon_glow` | 0.0–2.5 | Tight red rim glow hugging the crescents (no disc halo) |
| `density` | 0.25–2.0 | Grass blade / micro-blade count multiplier |
| `grass_height` | 0.4–2.0 | Blade length multiplier |
| `growth_speed` | 0.2–4.0 | Growth rate (maturity ≈ 6 s / `growth_speed`) |
| `wind_sway` | 0.0–2.5 | Bend amplitude |
| `wind_speed` | 0.0–3.0 | Wind time scale |
| `wind_bias` | −1.0–1.0 | Prevailing lean direction: negative = left, positive = right |
| `glow` | 0.0–2.5 | Bioluminescence of blades, plumes and glints |
| `bloom` | 0.0–2.5 | Post-process bloom strength |
| `light_pool` | 0.0–2.0 | Strength of the travelling pool of light (0 = uniform) |

Non-finite values are sanitised and every field is clamped to its range;
frame dimensions are capped at 4096 pixels.

</details>

Precedence for a live session: built-in defaults → `config.toml` → command
line (`--preset` applies on top of the loaded scene, `--seed`, `--fps`,
`--no-hud` override). Headless `--frame` mode never initialises a terminal and
never saves config.

## CLI

```text
moonmeadow [OPTIONS]

  --seed <U64>          Scene seed (overrides config)
  --fps <5..=240>       Target live frame rate (overrides config)
  --preset <NAME>       reference | breeze | tempest | bloom (case-insensitive)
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

### Headless PNG frames

`--frame <t>` renders one deterministic scene frame at local time `t` and
writes an RGB8 PNG without touching the terminal, stdin or your config.

```sh
# Mature meadow at 160 columns × 45 rows, upscaled 4× for viewing
moonmeadow --frame 8.0 --out frame.png --width 160 --height 45 --seed 1337 --scale 4

# Growth stages and presets
moonmeadow --frame 0.5 --out sprout.png --width 240 --height 66 --scale 3
moonmeadow --frame 8.0 --preset tempest --out tempest.png
```

The PNG size is `width * scale × height * 2 * scale` pixels (two vertical
pixels per terminal cell). Successful runs print nothing; usage errors exit
with code 2 and a message on stderr, runtime I/O errors with code 1.

## How it works

```text
(t, seed, SceneParams)
        │
        ▼
  scene::render ──────────────► Frame (RGB8, width × height pixels)
        │
        ▼
  frame_to_cells ──► half-block cells ──► overlay/HUD cells ──► DiffEncoder ──► ANSI
                                      (▀ fg/bg, █ uniform)      changed cells    DEC 2026 sync
```

### Scene (`src/scene/**`)

- **Pure and deterministic** — seeded SplitMix64 PRNG, deterministic sine/strand
  lookup tables and integer hash dither; no clocks, threads, global state or
  I/O. Time is phase-wrapped so negative or huge `t` stays harmless.
- **Moons** — crisp crescent SDFs (outer disc minus an offset cut-out disc) in
  flat saturated red with analytic anti-aliasing and a tight rim glow; centres
  are anchored by height around the frame centre so the pair keeps its gap and
  composition at every aspect ratio.
- **Meadow** — a quiet flow-combed fibrous under-canopy (short broken strands
  and clump pockets), thousands of hair-thin micro-blades, long hero arcs with
  feathery plumes and sparse irregular wisps at the ridge. A non-negative
  travelling gust wave, signed by the wind direction, bends roots, tips,
  plumes, glints and the fibre field together: with the default bias the whole
  field combs right/up-right in coherent 4 s swells, and `wind_bias < 0` flips
  the direction. All sparkle is elongated glints and razor-thin edge
  highlights inside the ~1.9 s light pool; there are no round sprites.
- **Growth** — per-blade delay and smoothstep duration; plumes and glints
  emerge with maturity, the fibre canopy, micro-blades and hero arcs all
  follow the same coverage. `growth_coverage(t, params)` is the closed-form
  mean growth used by tests (0 at `t ≤ 0`, monotone, 1.0 at ~6 s /
  `growth_speed`).
- **Post** — linear-light accumulation with 2× supersampling (row-sliced
  analytic capsule splats), resolve, tight two-scale bloom, filmic tonemap and
  sRGB encode. Hot paths use output-resolution canopy compositing, LUTs,
  paired RNG draws and area-based LOD to stay under the 60 fps budget.

### Terminal (`src/term/**`, `src/ui/**`, `src/app.rs`)

- **`frame_to_cells` / `DiffEncoder`** — maps every pair of pixel rows to one
  cell (`▀` top=fg bottom=bg; equal pixels collapse to `█`). Encoding diffs
  against the previous cell grid, emits synchronized-update markers
  `ESC[?2026h…l`, moves the cursor only on gaps and writes 24-bit SGR only for
  changed attributes. An unchanged frame emits zero bytes. Reusable
  `frame_to_cells_into` / `encode_into` / `encode_swap` paths avoid per-frame
  allocations and copies; the original allocating API is kept byte-identical.
- **`TerminalGuard`** — raw mode, alternate screen, hidden cursor and a panic
  hook that restores the terminal before printing; `Drop`/`restore` are
  idempotent.
- **Overlays** — cell-level settings, help and HUD drawn with single-width
  glyphs, clipped to any viewport. Slider tracks are capped at 18 cells with
  muted fills and an accent fill/knob only on the selected row. All overlay
  drawing is allocation-free (`FmtBuf` stack formatting, row-slice fills).
- **Live loop** — drains input, then renders on an absolute frame grid
  (`base + k·interval`) so render + encode time never stretches the period.
  Dirty input is folded into the next imminent frame for exactly one redraw
  per frame; overruns skip missed slots without bursts. Stdout is locked once-
  per-process and each frame is a single `write_all`.
- **Config (`src/config.rs`)** — serde TOML load/save, preset resolution,
  clamping and pretty round-trips. `src/main.rs` owns the clap CLI and the
  streaming RGB8 PNG writer.

### Layout

```text
src/
  frame.rs      RGB8 pixel framebuffer
  params.rs     SceneParams, ranges, presets
  scene/        pure deterministic renderer (moon, grass, noise, post, rng)
  term/         half-block cells, ANSI diff encoder, terminal session guard
  ui/           settings, help and HUD cell overlays
  config.rs     TOML configuration
  app.rs        pure state machine + crossterm live loop
  main.rs       CLI, headless PNG, live startup
tests/          golden, encoder ANSI emulator, determinism, growth, aspect, CLI, config, perf
benches/        render and live-path timings
```

## Performance

### Frame timings

Measured on the development machine (Linux, release, single thread, `cargo
bench`; numbers vary slightly with machine load). The scene gets more
expensive as the meadow matures, so the render range spans t = 1, 3 and 8 s:

| Frame (pixels) | Terminal cells | Render mean (t = 1–8 s) | Mature median (t = 8 s) | Mature fps |
| --- | --- | --- | --- | --- |
| 120×72 | 120×36 | 2.0–4.2 ms | 3.93 ms | 255 |
| 160×80 | 160×40 | 2.7–5.8 ms | 5.20 ms | 192 |
| 160×90 | 160×45 | 2.7–5.9 ms | 5.20 ms | 192 |
| 220×185 | 220×93 | 4.2–7.3 ms | 7.33 ms | 137 |
| 240×120 | 240×60 | 3.7–8.2 ms | 7.52 ms | 133 |
| 320×160 | 320×80 | 4.7–10.8 ms | 9.78 ms | 102 |

The ignored release perf test at 160×80 (t = 1, 3, 8) reports mean 4.02 ms,
median 4.44 ms, p95 5.32 ms (≈225 fps).

### Full 60 fps path

`cargo test --release --test perf -- --ignored --nocapture` measures the
complete live frame (`App::redraw_into`: scene render + half-block conversion +
HUD or settings overlay + diff encode) over 90 frames at mature t ≈ 8 s, with
the bloom slider changing every frame in settings mode:

| Frame (pixels) | Mode | Mean | P95 | Median fps |
| --- | --- | --- | --- | --- |
| 160×80 | HUD | 5.24 ms | 5.87 ms | 195 |
| 160×80 | settings | 5.35 ms | 6.92 ms | 196 |
| 160×90 | HUD | 5.42 ms | 6.94 ms | 195 |
| 160×90 | settings | 5.58 ms | 7.60 ms | 196 |
| 220×185 | HUD | 8.04 ms | 10.72 ms | 132 |
| 220×185 | settings | 8.02 ms | 10.10 ms | 132 |
| 240×120 | HUD | 8.13 ms | 10.31 ms | 130 |
| 240×120 | settings | 8.18 ms | 10.12 ms | 129 |

Every case sits comfortably inside the 16.6 ms (60 fps) budget, and opening or
adjusting the settings panel costs essentially nothing (the overlay itself
draws in 4–6 µs; the terminal-side convert + overlay + encode pipeline is
<0.9 ms even on large frames, measured with `cargo test --release --lib
perf_terminal_pipeline -- --ignored --nocapture`). The live loop paces frames
on an absolute 60 Hz grid and skips missed slots cleanly instead of drifting.

The table excludes stdout write and terminal emulator painting. Moving grass
emits ≈52 KB of ANSI per frame at 160×80 and ≈176 KB at 220×185, so a slow
remote link can become the limiter before the renderer does. On very large
220×185 **cells** (220×370 pixels) the renderer + terminal pipeline measures
≈12.2 ms mean / ≈16 ms p95, still around 60 fps with occasional skipped slots.
Unchanged frames emit zero bytes.

## Development

```sh
cargo test                 # unit + integration tests (golden fixtures included)
cargo test --release       # same, optimized
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo bench                # frame + live encode path timings
cargo test --release --test perf -- --ignored --nocapture
UPDATE_GOLDEN=1 cargo test --test golden   # re-bless golden fixtures
```

`cargo test` and `cargo test --release` both pass **213 tests, 0 failures**
(6 ignored dev/perf helpers, run explicitly with `--ignored`). CI runs
`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`,
`cargo test --locked` and a release build on every push.

- `tests/golden.rs` + `tests/fixtures/golden/` — seven golden PNGs rendered
  end-to-end through the CLI (early/growing/mature growth, second seed,
  tempest, bloom, square aspect), compared with per-channel tolerance and
  black/blank/moonless/meadowless guards.
- `tests/encoder.rs` — a strict ANSI screen emulator reconstructs full frames
  from emitted bytes and checks diff minimality, cursor moves, SGR attribute
  discipline, resize/reset, no-op encodes and byte-equivalence of the reusable
  buffer APIs (`frame_to_cells_into`, `encode_into`, `encode_swap`).
- `tests/determinism.rs`, `tests/aspect.rs`, `tests/wind.rs` — purity and
  parallel determinism, sensitivity to seed/time/params/presets, sanitisation
  of non-finite params, odd/zero/capped dimensions; two separate crescents
  with a visible gap across six aspect ratios; default/+bias grass leans
  right, negative bias leans left across seeds.
- `tests/growth.rs` — coverage monotonicity and saturation, `growth_speed`
  scaling, frame-level green-energy progression from sprouts to maturity, and
  continued motion after maturity.
- `tests/config.rs`, `tests/cli.rs`, `tests/contract.rs` — config parsing,
  preset resolution, clamping, round-trips, save/load, missing/invalid files;
  headless RGB8 PNG/dimensions/scale, isolated config, exit codes, usage-error
  matrix, `--help`/`--version` and non-TTY live-mode error.
- `tests/perf.rs`, `benches/render.rs` — ignored release perf tests (render
  and full live pipeline incl. settings) and the custom benchmark harness for
  six frame sizes plus the live encode path.

## Notes & limitations

- Truecolor and single-width Unicode block/box glyphs are assumed; terminals
  that render ambiguous-width glyphs as wide may misalign overlays. Overlays
  avoid emoji, CJK and combining glyphs.
- HUD and overlays are cell-level; headless PNG output is the pure scene.
- Pausing freezes local animation time (growth, wind and light); overlays and
  input still redraw.
- `g` restarts growth at `t = 0`; pressing it while paused shows the freshly
  planted frame until resumed.
- Live mode requires stdin and stdout to be terminals; in scripts or pipelines
  use `--frame <t> --out <file.png>`.
- Golden PNG tests allow a small tolerance to absorb cross-platform float
  drift; the same build is bit-for-bit deterministic.

## License

[MIT](LICENSE) © 2026 rootgun

Built with [crossterm](https://github.com/crossterm-rs/crossterm),
[serde](https://serde.rs), [toml](https://github.com/toml-rs/toml),
[clap](https://github.com/clap-rs/clap) and
[png](https://github.com/image-rs/image-png). Project subagents used during
development live in `.opencode/agents/`.
