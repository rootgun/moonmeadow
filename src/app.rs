//! Live TUI application state and event loop. Owned by the terminal agent.
//!
//! State transitions live in pure methods on [`App`] (testable without a
//! terminal); [`run`] is the thin crossterm loop that feeds keys, resize
//! events and real time into the app and writes encoded diffs to stdout.

use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::config::{Config, MAX_FPS, MIN_FPS};
use crate::params::{Preset, SceneParams};
use crate::term::{Cell, DiffEncoder, frame_to_cells_into};
use crate::ui;
use crate::ui::layout::PANEL_BG;
use crate::ui::settings::{HUD_ROW, PRESET_ROW, SETTINGS_ROWS, SLIDERS};

/// Largest time step accepted by [`App::advance`] so a stalled event loop
/// cannot teleport the meadow's growth.
pub const MAX_TIME_STEP: f32 = 0.1;
/// Fine slider step (one Left/Right press).
pub const SLIDER_STEP: f32 = 0.05;
/// Multiplier applied to [`SLIDER_STEP`] when Shift is held.
pub const COARSE_MULTIPLIER: f32 = 5.0;

/// Which overlay (if any) is currently open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overlay {
    #[default]
    None,
    Settings,
    Help,
}

/// What a key press asks the event loop to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Key was ignored or changed nothing visible.
    None,
    /// State or visuals changed: redraw promptly.
    Redraw,
    /// Quit the live loop.
    Quit,
}

/// Footer status message after a save attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusMessage {
    pub text: String,
    pub error: bool,
}

/// Deterministic next seed: one SplitMix64 output step from `seed`.
pub fn next_seed(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn round2(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

/// Complete live application state.
pub struct App {
    pub seed: u64,
    pub scene: SceneParams,
    pub fps: u32,
    pub hud: bool,
    pub local_t: f32,
    pub paused: bool,
    /// `Some` while the scene matches a built-in preset; `None` once a slider
    /// or the HUD toggle has been adjusted (label "Custom").
    pub preset: Option<Preset>,
    pub config_path: PathBuf,
    pub overlay: Overlay,
    /// Selected settings row index (`0..SETTINGS_ROWS`).
    pub selected: usize,
    pub status: Option<StatusMessage>,
    pub encoder: DiffEncoder,
    pub cols: u16,
    pub rows: u16,
}

impl App {
    /// Build the app from a (normalized) config for a `cols × rows` terminal.
    /// Local time starts at `0.0`, unpaused, with no overlay.
    pub fn new(config: &Config, config_path: PathBuf, cols: u16, rows: u16) -> Self {
        let mut scene = config.scene.clone();
        scene.width = cols as u32;
        scene.height = rows as u32 * 2;
        scene.normalize();
        // Claim a built-in preset only when the scene really matches it; a
        // `[scene]` table with custom values shows up as "Custom".
        let preset = Preset::from_name(&config.preset).filter(|preset| {
            let mut expected = preset.params();
            expected.width = scene.width;
            expected.height = scene.height;
            scene == expected
        });
        Self {
            seed: config.seed,
            scene,
            fps: config.fps.clamp(MIN_FPS, MAX_FPS),
            hud: config.hud,
            local_t: 0.0,
            paused: false,
            preset,
            config_path,
            overlay: Overlay::None,
            selected: PRESET_ROW,
            status: None,
            encoder: DiffEncoder::new(cols, rows),
            cols,
            rows,
        }
    }

    /// Display label of the current preset ("Reference", ..., or "Custom").
    pub fn preset_label(&self) -> &'static str {
        match self.preset {
            Some(preset) => preset.label(),
            None => "Custom",
        }
    }

    /// Config preset string: canonical built-in name or `"custom"`.
    pub fn preset_name(&self) -> &'static str {
        match self.preset {
            Some(preset) => preset.name(),
            None => "custom",
        }
    }

    /// Snapshot of the persistable configuration (normalized).
    pub fn snapshot(&self) -> Config {
        let mut cfg = Config {
            seed: self.seed,
            fps: self.fps,
            hud: self.hud,
            preset: self.preset_name().to_string(),
            scene: self.scene.clone(),
        };
        cfg.normalize();
        cfg
    }

    /// Advance local time by `dt` seconds unless paused. A single step is
    /// capped at [`MAX_TIME_STEP`]; non-finite or negative steps are ignored.
    pub fn advance(&mut self, dt: f32) {
        if self.paused || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.local_t += dt.min(MAX_TIME_STEP);
    }

    /// Apply a terminal resize: update dimensions, scene size, encoder grid
    /// and force a full redraw on the next encode.
    pub fn handle_resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.scene.width = cols as u32;
        self.scene.height = rows as u32 * 2;
        self.scene.normalize();
        self.encoder.resize(cols, rows);
        self.selected = self.selected.min(SETTINGS_ROWS - 1);
    }

    /// Save the current config (seed, fps, hud, preset, scene) to the config
    /// path and record a footer status message. Returns `true` on success.
    pub fn save_config(&mut self) -> bool {
        let cfg = self.snapshot();
        let (text, error) = match cfg.save(&self.config_path) {
            Ok(()) => (format!("saved to {}", self.config_path.display()), false),
            Err(err) => (format!("save failed: {err}"), true),
        };
        self.status = Some(StatusMessage { text, error });
        !error
    }

    /// Render the scene, paint the active overlay/HUD and return the cell grid.
    pub fn render_cells(&self) -> Vec<Cell> {
        let frame = crate::render(self.local_t, self.seed, &self.scene);
        self.compose(&frame)
    }

    /// Paint overlay/HUD on top of cells derived from `frame` and return an
    /// encoded diff against the previously displayed grid.
    pub fn redraw(&mut self) -> Vec<u8> {
        let mut cells = Vec::new();
        let mut out = Vec::new();
        self.redraw_into(&mut cells, &mut out);
        out
    }

    /// Allocation-free live path: render the scene, compose it (plus the
    /// active overlay or HUD) into the reusable `cells` buffer and encode the
    /// diff into the reusable `out` buffer. `out` is cleared first; both
    /// buffers keep their capacity across calls, so steady-state frames do not
    /// allocate (apart from the scene's own frame buffer). Returns `true` when
    /// `out` holds updated ANSI bytes.
    pub fn redraw_into(&mut self, cells: &mut Vec<Cell>, out: &mut Vec<u8>) -> bool {
        let frame = crate::render(self.local_t, self.seed, &self.scene);
        self.compose_into(cells, &frame);
        if self.encoder.cols() != self.cols || self.encoder.rows() != self.rows {
            self.encoder.resize(self.cols, self.rows);
        }
        self.encoder.encode_swap(cells, out)
    }

    /// Convert `frame` to half-block cells sized exactly `cols × rows`, then
    /// paint the active overlay (or the HUD when no overlay is open).
    pub fn compose(&self, frame: &crate::Frame) -> Vec<Cell> {
        let mut cells = Vec::new();
        self.compose_into(&mut cells, frame);
        cells
    }

    /// Like [`App::compose`], but reuses the caller's `cells` allocation.
    pub fn compose_into(&self, cells: &mut Vec<Cell>, frame: &crate::Frame) {
        let cols = self.cols;
        let rows = self.rows;
        frame_to_cells_into(frame, cells);
        let want = cols as usize * rows as usize;
        if cells.len() != want {
            cells.resize(want, Cell::blank(PANEL_BG));
        }
        self.draw_overlay(cells.as_mut_slice());
    }

    /// Paint the active overlay (or the HUD when no overlay is open) onto a
    /// `cols × rows` cell grid.
    fn draw_overlay(&self, grid: &mut [Cell]) {
        let cols = self.cols;
        let rows = self.rows;
        match self.overlay {
            Overlay::None => {
                if self.hud {
                    ui::hud::draw(
                        grid,
                        cols,
                        rows,
                        &ui::hud::HudView {
                            seed: self.seed,
                            t: self.local_t,
                            fps: self.fps,
                            paused: self.paused,
                        },
                    );
                }
            }
            Overlay::Settings => {
                let status = self.status.as_ref().map(|s| ui::settings::StatusLine {
                    text: s.text.as_str(),
                    error: s.error,
                });
                ui::settings::draw(
                    grid,
                    cols,
                    rows,
                    &ui::settings::SettingsView {
                        selected: self.selected,
                        preset_label: self.preset_label(),
                        scene: &self.scene,
                        hud: self.hud,
                        status,
                    },
                );
            }
            Overlay::Help => {
                ui::help::draw(
                    grid,
                    cols,
                    rows,
                    &ui::help::HelpView {
                        seed: self.seed,
                        preset_label: self.preset_label(),
                        scene: &self.scene,
                    },
                );
            }
        }
    }

    /// Handle one key event and report what the event loop should do.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        if matches!(key.kind, KeyEventKind::Release) {
            return Action::None;
        }
        let mods = key.modifiers;
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let shift = mods.contains(KeyModifiers::SHIFT);
        let code = key.code;

        // Ctrl+C quits from anywhere; other Ctrl combos are ignored.
        if ctrl {
            if let KeyCode::Char(c) = code
                && c.eq_ignore_ascii_case(&'c')
            {
                return Action::Quit;
            }
            return Action::None;
        }

        let lower = match code {
            KeyCode::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };

        // `q` quits globally, including while an overlay is open.
        if lower == Some('q') {
            return Action::Quit;
        }
        let coarse = shift || matches!(code, KeyCode::Char(c) if c.is_ascii_uppercase());

        // Settings-specific keys take priority over the global help toggle.
        if self.overlay == Overlay::Settings {
            match code {
                KeyCode::Up => {
                    self.move_selection(-1);
                    return Action::Redraw;
                }
                KeyCode::Down => {
                    self.move_selection(1);
                    return Action::Redraw;
                }
                KeyCode::Left => {
                    self.adjust_selected(-1, coarse);
                    return Action::Redraw;
                }
                KeyCode::Right => {
                    self.adjust_selected(1, coarse);
                    return Action::Redraw;
                }
                KeyCode::Enter => {
                    if self.selected == HUD_ROW {
                        self.toggle_hud();
                        return Action::Redraw;
                    }
                    return Action::None;
                }
                KeyCode::Esc => {
                    self.close_overlay();
                    return Action::Redraw;
                }
                KeyCode::Char('?') => {
                    // Switch to help; settings closes.
                    self.overlay = Overlay::Help;
                    self.status = None;
                    return Action::Redraw;
                }
                _ => {}
            }
            match lower {
                Some('k') => {
                    self.move_selection(-1);
                    return Action::Redraw;
                }
                Some('j') => {
                    self.move_selection(1);
                    return Action::Redraw;
                }
                Some('h') => {
                    self.adjust_selected(-1, coarse);
                    return Action::Redraw;
                }
                Some('l') => {
                    self.adjust_selected(1, coarse);
                    return Action::Redraw;
                }
                Some('w') => {
                    self.save_config();
                    return Action::Redraw;
                }
                Some('s') => {
                    self.close_overlay();
                    return Action::Redraw;
                }
                _ => {}
            }
        }

        // Global keys: also active while overlays are open (unless consumed
        // above).
        match code {
            KeyCode::Char(' ') => {
                self.paused = !self.paused;
                return Action::Redraw;
            }
            KeyCode::Esc => {
                if self.overlay != Overlay::None {
                    self.close_overlay();
                    return Action::Redraw;
                }
                return Action::None;
            }
            _ => {}
        }
        match lower {
            Some('g') => {
                self.local_t = 0.0;
                return Action::Redraw;
            }
            Some('r') => {
                self.seed = next_seed(self.seed);
                return Action::Redraw;
            }
            Some('s') => {
                if self.overlay == Overlay::Settings {
                    self.close_overlay();
                } else {
                    // None -> Settings, Help -> Settings.
                    self.overlay = Overlay::Settings;
                    self.status = None;
                }
                return Action::Redraw;
            }
            Some('?') => {
                if self.overlay == Overlay::Help {
                    self.close_overlay();
                } else {
                    // None -> Help, Settings -> Help (handled above too).
                    self.overlay = Overlay::Help;
                    self.status = None;
                }
                return Action::Redraw;
            }
            Some('h') => {
                match self.overlay {
                    Overlay::Help => self.close_overlay(),
                    Overlay::None => {
                        self.overlay = Overlay::Help;
                        self.status = None;
                    }
                    Overlay::Settings => return Action::None,
                }
                return Action::Redraw;
            }
            _ => {}
        }
        Action::None
    }

    fn move_selection(&mut self, delta: isize) {
        let max = (SETTINGS_ROWS - 1) as isize;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
    }

    fn close_overlay(&mut self) {
        self.overlay = Overlay::None;
        self.status = None;
    }

    fn toggle_hud(&mut self) {
        self.hud = !self.hud;
        self.preset = None;
        self.status = None;
    }

    /// Adjust the selected settings row: `direction` is -1 (left) or +1
    /// (right). `coarse` multiplies slider steps by [`COARSE_MULTIPLIER`].
    fn adjust_selected(&mut self, direction: i8, coarse: bool) {
        if self.selected == PRESET_ROW {
            let target = match (self.preset, direction >= 0) {
                (Some(preset), true) => preset.next(),
                (Some(preset), false) => preset.prev(),
                (None, true) => Preset::ALL[0],
                (None, false) => Preset::ALL[Preset::ALL.len() - 1],
            };
            target.apply(&mut self.scene);
            self.scene.normalize();
            self.preset = Some(target);
            self.status = None;
            return;
        }
        if self.selected == HUD_ROW {
            self.toggle_hud();
            return;
        }

        let spec = &SLIDERS[self.selected - 1];
        let sign = if direction < 0 { -1.0f32 } else { 1.0f32 };
        let step = SLIDER_STEP * if coarse { COARSE_MULTIPLIER } else { 1.0 };
        let current = (spec.get)(&self.scene);
        let raw = current + sign * step;
        let mut next = round2(raw).clamp(spec.range.0, spec.range.1);
        if next == 0.0 {
            next = 0.0; // avoid -0.0
        }
        (spec.set)(&mut self.scene, next);
        self.preset = None;
        self.status = None;
    }
}

fn frame_interval(fps: u32) -> Duration {
    let fps = fps.clamp(MIN_FPS, MAX_FPS) as f64;
    Duration::from_secs_f64(1.0 / fps)
}

fn poll_event(timeout: Duration) -> io::Result<bool> {
    loop {
        match event::poll(timeout) {
            Ok(ready) => return Ok(ready),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

fn read_event() -> io::Result<Event> {
    loop {
        match event::read() {
            Ok(ev) => return Ok(ev),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

/// Apply one terminal event; returns `true` when the app should quit.
fn apply_event(app: &mut App, ev: Event, dirty: &mut bool, clear: &mut bool) -> bool {
    match ev {
        Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
            match app.handle_key(key) {
                Action::Quit => return true,
                Action::Redraw => *dirty = true,
                Action::None => {}
            }
        }
        Event::Resize(cols, rows) => {
            app.handle_resize(cols, rows);
            *clear = true;
            *dirty = true;
        }
        _ => {}
    }
    false
}

/// Compute the next frame deadline for a fixed-rate scheduler.
///
/// * `base` is the deadline that was due, or `None` for the first frame.
/// * `after` is the time at which the frame finished rendering.
///
/// If the frame finished before its deadline (`after < base`, e.g. a
/// key-triggered early redraw), the deadline is kept so the cadence is not
/// shifted. Otherwise the next slot strictly after `after` is returned:
/// deadlines stay anchored to the original grid and any missed slots are
/// skipped, so a slow frame never causes a catch-up spiral.
fn next_deadline(base: Option<Instant>, interval: Duration, after: Instant) -> Instant {
    if interval.is_zero() {
        return after;
    }
    match base {
        Some(base) if after < base => base,
        Some(base) => {
            let step = interval.as_nanos().max(1);
            let elapsed = after.duration_since(base).as_nanos();
            let slots = (elapsed / step).min(u32::MAX as u128 - 1) as u32 + 1;
            base.checked_add(interval.saturating_mul(slots))
                .unwrap_or_else(|| after + interval)
        }
        None => after + interval,
    }
}

/// While frames are scheduled at least ~50 fps, key-driven redraws that land
/// close to the next deadline are folded into that frame (at most one frame of
/// input latency) so holding a key never causes burst renders or uneven
/// pacing. Below ~50 fps (or when paused) input redraws happen immediately
/// when they are further than this window from the next frame.
const DIRTY_FOLD_WINDOW: Duration = Duration::from_millis(20);

/// Run the live event loop. The caller must already hold a [`TerminalGuard`]
/// (`crate::term::TerminalGuard`).
///
/// Frames are scheduled against absolute deadlines at the target fps (not
/// "fps after the previous frame finished"), so rendering and output time do
/// not lower the frame rate while they fit in the budget. Missed deadlines are
/// skipped instead of accumulating. State changes (keys, resize) mark the
/// frame dirty: while running they are folded into an imminent scheduled frame
/// (always the case at 60 fps) or redrawn immediately when the next deadline
/// is farther away; while paused they redraw immediately. Paused idle polls
/// with a 50 ms timeout and redraws nothing. Cell grids, ANSI byte buffers and
/// the stdout lock are reused for the lifetime of the loop.
pub fn run(mut app: App) -> io::Result<()> {
    let mut dirty = true;
    let mut clear = false;
    let mut last_tick = Instant::now();
    let mut next_due: Option<Instant> = None;
    let mut cells: Vec<Cell> = Vec::new();
    let mut out: Vec<u8> = Vec::new();
    let stdout = io::stdout();
    let mut stdout = stdout.lock();

    loop {
        // Advance scene time from the real clock (capped step, frozen when
        // paused).
        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32();
        last_tick = now;
        app.advance(dt);

        let interval = frame_interval(app.fps);
        let due = !app.paused
            && match next_due {
                Some(due) => now >= due,
                None => true,
            };
        // Coalesce a state change into the next scheduled frame when that
        // frame is imminent (always the case at 60 fps); otherwise draw now.
        let fold_into_next = dirty
            && !due
            && !clear
            && !app.paused
            && next_due.is_some_and(|d| {
                d.saturating_duration_since(now) <= interval.min(DIRTY_FOLD_WINDOW)
            });

        if !due && (!dirty || fold_into_next) {
            // Wait for input or the next frame deadline. While paused (and
            // clean) poll at 50 ms so idle CPU stays near zero.
            let timeout = if app.paused {
                Duration::from_millis(50)
            } else {
                match next_due {
                    Some(d) => d.saturating_duration_since(Instant::now()),
                    None => Duration::ZERO,
                }
            };
            if poll_event(timeout)? {
                let mut quit = false;
                let mut next_event = Some(read_event()?);
                while let Some(ev) = next_event {
                    if apply_event(&mut app, ev, &mut dirty, &mut clear) {
                        quit = true;
                        break;
                    }
                    next_event = if poll_event(Duration::ZERO)? {
                        Some(read_event()?)
                    } else {
                        None
                    };
                }
                if quit {
                    return Ok(());
                }
            }
            continue;
        }

        // Draw a frame. Drain anything already queued on stdin first so this
        // frame reflects the latest keys (including slider adjustments).
        let mut quit = false;
        while poll_event(Duration::ZERO)? {
            let ev = read_event()?;
            if apply_event(&mut app, ev, &mut dirty, &mut clear) {
                quit = true;
                break;
            }
        }
        if quit {
            return Ok(());
        }

        let changed = app.redraw_into(&mut cells, &mut out);
        if clear {
            stdout.write_all(b"\x1b[2J")?;
            clear = false;
        }
        if changed && !out.is_empty() {
            stdout.write_all(&out)?;
        }
        stdout.flush()?;
        dirty = false;
        if app.paused {
            next_due = None;
        } else {
            let after = Instant::now();
            next_due = Some(next_deadline(next_due, interval, after));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{RANGE_GLOW, RANGE_MOON_SIZE, RANGE_WIND_BIAS};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn key_mod(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    fn temp_path(tag: &str) -> (PathBuf, PathBuf) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "moonmeadow_app_test_{}_{}_{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        (dir, path)
    }

    fn app_with(cols: u16, rows: u16) -> App {
        // Tests that never press `w` in settings never touch this path.
        App::new(
            &Config::default(),
            PathBuf::from("/tmp/moonmeadow-app-test-unused.toml"),
            cols,
            rows,
        )
    }

    fn cells_text(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.ch).collect()
    }

    fn all_sliders() -> impl Iterator<Item = usize> {
        1..SETTINGS_ROWS - 1
    }

    #[test]
    fn next_seed_is_deterministic_and_moves() {
        assert_eq!(next_seed(1337), next_seed(1337));
        assert_ne!(next_seed(1337), 1337);
        let a = next_seed(1);
        let b = next_seed(a);
        assert_ne!(a, b);
        assert_eq!(next_seed(0), 0xe220_a839_7b1d_cdaf);
    }

    #[test]
    fn app_new_applies_config_and_dimensions() {
        let cfg = Config {
            seed: 77,
            fps: 30,
            hud: false,
            preset: "breeze".into(),
            scene: Preset::Breeze.params(),
        };
        let path = PathBuf::from("/tmp/does-not-matter.toml");
        let app = App::new(&cfg, path, 40, 12);
        assert_eq!(app.seed, 77);
        assert_eq!(app.fps, 30);
        assert!(!app.hud);
        assert_eq!(app.local_t, 0.0);
        assert!(!app.paused);
        assert_eq!(app.preset, Some(Preset::Breeze));
        assert_eq!(app.preset_label(), "Breeze");
        assert_eq!(app.preset_name(), "breeze");
        assert_eq!((app.scene.width, app.scene.height), (40, 24));
        assert_eq!(app.scene.wind_sway, Preset::Breeze.params().wind_sway);
        assert_eq!((app.cols, app.rows), (40, 12));
        assert_eq!((app.encoder.cols(), app.encoder.rows()), (40, 12));
        assert_eq!(app.overlay, Overlay::None);
    }

    #[test]
    fn unknown_preset_in_config_is_treated_as_custom() {
        let cfg = Config {
            preset: "custom".into(),
            ..Config::default()
        };
        let app = App::new(&cfg, PathBuf::from("/tmp/x.toml"), 20, 5);
        assert_eq!(app.preset, None);
        assert_eq!(app.preset_label(), "Custom");
        assert_eq!(app.preset_name(), "custom");
    }

    #[test]
    fn quit_keys_work_globally_and_ignore_key_release() {
        let mut app = app_with(40, 12);
        assert_eq!(app.handle_key(key(KeyCode::Char('q'))), Action::Quit);
        assert_eq!(
            app.handle_key(key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Quit
        );
        assert_eq!(
            app.handle_key(key_mod(KeyCode::Char('C'), KeyModifiers::CONTROL)),
            Action::Quit
        );

        // Quit also works while overlays are open.
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.overlay, Overlay::Settings);
        assert_eq!(app.handle_key(key(KeyCode::Char('q'))), Action::Quit);
        assert_eq!(
            app.handle_key(key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Quit
        );
        app.handle_key(key(KeyCode::Esc));
        app.handle_key(key(KeyCode::Char('?')));
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.handle_key(key(KeyCode::Char('q'))), Action::Quit);

        // Key releases are ignored (e.g. terminals reporting release events).
        let mut release = key(KeyCode::Char('q'));
        release.kind = KeyEventKind::Release;
        assert_eq!(app.handle_key(release), Action::None);
        // Repeat events are handled like presses.
        let mut repeat = key(KeyCode::Char(' '));
        repeat.kind = KeyEventKind::Repeat;
        assert_eq!(app.handle_key(repeat), Action::Redraw);
        assert!(app.paused);
    }

    #[test]
    fn space_freezes_and_resumes_local_time() {
        let mut app = app_with(40, 12);
        assert_eq!(app.handle_key(key(KeyCode::Char(' '))), Action::Redraw);
        assert!(app.paused);
        app.advance(0.05);
        assert_eq!(app.local_t, 0.0);
        app.advance(5.0);
        assert_eq!(app.local_t, 0.0);

        assert_eq!(app.handle_key(key(KeyCode::Char(' '))), Action::Redraw);
        assert!(!app.paused);
        app.advance(0.05);
        assert!((app.local_t - 0.05).abs() < 1e-6);
        // A single step is capped at MAX_TIME_STEP so stalls don't jump.
        app.advance(30.0);
        assert!((app.local_t - 0.15).abs() < 1e-6);
        // Negative and non-finite steps are ignored.
        app.advance(-1.0);
        app.advance(f32::NAN);
        app.advance(f32::INFINITY);
        assert!((app.local_t - 0.15).abs() < 1e-6);
    }

    #[test]
    fn g_regrows_without_changing_pause_state() {
        let mut app = app_with(40, 12);
        app.local_t = 7.5;
        app.paused = true;
        assert_eq!(app.handle_key(key(KeyCode::Char('g'))), Action::Redraw);
        assert_eq!(app.local_t, 0.0);
        assert!(app.paused, "regrow keeps the paused state");

        app.paused = false;
        app.local_t = 3.0;
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.local_t, 0.0);
        assert!(!app.paused);
    }

    #[test]
    fn r_picks_next_seed_and_keeps_local_time() {
        let mut app = app_with(40, 12);
        app.local_t = 2.5;
        let before = app.seed;
        assert_eq!(app.handle_key(key(KeyCode::Char('r'))), Action::Redraw);
        assert_eq!(app.seed, next_seed(before));
        assert_ne!(app.seed, before);
        assert_eq!(app.local_t, 2.5);
    }

    #[test]
    fn overlay_toggles_and_escape() {
        let mut app = app_with(40, 12);
        // Esc with no overlay is ignored.
        assert_eq!(app.handle_key(key(KeyCode::Esc)), Action::None);
        assert_eq!(app.overlay, Overlay::None);

        assert_eq!(app.handle_key(key(KeyCode::Char('s'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::Settings);
        assert_eq!(app.handle_key(key(KeyCode::Char('s'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::None);

        assert_eq!(app.handle_key(key(KeyCode::Char('?'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.handle_key(key(KeyCode::Char('?'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::None);

        // `h` toggles help when not in settings.
        assert_eq!(app.handle_key(key(KeyCode::Char('h'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.handle_key(key(KeyCode::Char('h'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::None);

        // Esc closes any overlay.
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.handle_key(key(KeyCode::Esc)), Action::Redraw);
        assert_eq!(app.overlay, Overlay::None);
        app.handle_key(key(KeyCode::Char('?')));
        assert_eq!(app.handle_key(key(KeyCode::Esc)), Action::Redraw);
        assert_eq!(app.overlay, Overlay::None);

        // s switches Help -> Settings, and ? switches Settings -> Help.
        app.handle_key(key(KeyCode::Char('?')));
        assert_eq!(app.overlay, Overlay::Help);
        assert_eq!(app.handle_key(key(KeyCode::Char('s'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::Settings);
        assert_eq!(app.handle_key(key(KeyCode::Char('?'))), Action::Redraw);
        assert_eq!(app.overlay, Overlay::Help);
    }

    #[test]
    fn settings_navigation_moves_and_clamps() {
        let mut app = app_with(40, 12);
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.selected, 0);
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.selected, 0);
        assert_eq!(app.handle_key(key(KeyCode::Down)), Action::Redraw);
        assert_eq!(app.selected, 1);
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected, 2);
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.selected, 1);
        for _ in 0..50 {
            app.handle_key(key(KeyCode::Down));
        }
        assert_eq!(app.selected, HUD_ROW);
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.selected, HUD_ROW);
        for _ in 0..50 {
            app.handle_key(key(KeyCode::Up));
        }
        assert_eq!(app.selected, PRESET_ROW);
        // Global keys still toggle pause/regrow/seed in the overlay.
        assert_eq!(app.handle_key(key(KeyCode::Char(' '))), Action::Redraw);
        assert!(app.paused);
    }

    #[test]
    fn slider_steps_clamp_and_mark_custom() {
        let mut app = app_with(40, 12);
        app.handle_key(key(KeyCode::Char('s')));
        app.handle_key(key(KeyCode::Down)); // moon_size
        assert_eq!(app.selected, 1);
        assert_eq!(app.preset, Some(Preset::Reference));

        // Fine step +0.05.
        app.handle_key(key(KeyCode::Right));
        assert!((app.scene.moon_size - 1.05).abs() < 1e-6);
        assert_eq!(app.preset, None);
        assert_eq!(app.preset_label(), "Custom");

        // Fine step -0.05 via `h`.
        app.handle_key(key(KeyCode::Char('h')));
        assert!((app.scene.moon_size - 1.00).abs() < 1e-6);

        // Shift+Right is a coarse 5x step (+0.25).
        app.handle_key(key_mod(KeyCode::Right, KeyModifiers::SHIFT));
        assert!((app.scene.moon_size - 1.25).abs() < 1e-6);
        // Uppercase H/L also work as coarse left/right.
        app.handle_key(key(KeyCode::Char('L')));
        assert!((app.scene.moon_size - 1.50).abs() < 1e-6);
        app.handle_key(key(KeyCode::Char('H')));
        assert!((app.scene.moon_size - 1.25).abs() < 1e-6);

        // Clamp at the upper bound.
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Right));
        }
        assert_eq!(app.scene.moon_size, RANGE_MOON_SIZE.1);
        // Clamp at the lower bound.
        for _ in 0..200 {
            app.handle_key(key(KeyCode::Left));
        }
        assert_eq!(app.scene.moon_size, RANGE_MOON_SIZE.0);

        // Every slider stays within its declared range after arbitrary input.
        for slider in all_sliders() {
            app.selected = slider;
            for _ in 0..300 {
                app.handle_key(key(KeyCode::Right));
            }
            let spec = &SLIDERS[slider - 1];
            let v = (spec.get)(&app.scene);
            assert!(
                v >= spec.range.0 && v <= spec.range.1,
                "{} out of range: {v}",
                spec.label
            );
            for _ in 0..600 {
                app.handle_key(key(KeyCode::Left));
            }
            let v = (spec.get)(&app.scene);
            assert_eq!(v, spec.range.0, "{} should clamp at min", spec.label);
            // Values are clean two-decimal numbers.
            assert!((v * 100.0 - (v * 100.0).round()).abs() < 1e-3);
        }
    }

    #[test]
    fn wind_bias_is_signed_and_sliders_write_expected_fields() {
        let mut app = app_with(40, 12);
        app.handle_key(key(KeyCode::Char('s')));
        app.selected = 8; // wind_bias
        assert_eq!(SLIDERS[7].label, "wind bias");
        app.handle_key(key(KeyCode::Left));
        assert!((app.scene.wind_bias - 0.25).abs() < 1e-6);
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Left));
        }
        assert_eq!(app.scene.wind_bias, RANGE_WIND_BIAS.0);
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Right));
        }
        assert_eq!(app.scene.wind_bias, RANGE_WIND_BIAS.1);
        assert_eq!(app.preset, None);

        // glow slider is row index 9.
        app.selected = 9;
        assert_eq!(SLIDERS[8].label, "glow");
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Left));
        }
        assert_eq!(app.scene.glow, RANGE_GLOW.0);
    }

    #[test]
    fn preset_row_cycles_and_preserves_dimensions() {
        let mut app = app_with(40, 12);
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.selected, PRESET_ROW);
        assert_eq!(app.preset, Some(Preset::Reference));
        assert_eq!(app.scene, Preset::Reference.params().tap_dims(40, 24));

        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.preset, Some(Preset::Breeze));
        assert_eq!(app.scene.wind_sway, Preset::Breeze.params().wind_sway);
        assert_eq!((app.scene.width, app.scene.height), (40, 24));

        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.preset, Some(Preset::Tempest));
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.preset, Some(Preset::Bloom));
        assert_eq!((app.scene.width, app.scene.height), (40, 24));
        app.handle_key(key(KeyCode::Right));
        assert_eq!(
            app.preset,
            Some(Preset::Reference),
            "cycles forward to Reference"
        );

        // Left wraps backwards.
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.preset, Some(Preset::Bloom));
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.preset, Some(Preset::Tempest));
        assert_eq!((app.scene.width, app.scene.height), (40, 24));

        // From custom, Right picks the first preset and Left the last.
        app.preset = None;
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.preset, Some(Preset::Reference));
        app.preset = None;
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.preset, Some(Preset::Bloom));
    }

    #[test]
    fn hud_row_toggles_with_left_right_or_enter_and_marks_custom() {
        let mut app = app_with(40, 12);
        assert!(app.hud);
        app.handle_key(key(KeyCode::Char('s')));
        app.selected = HUD_ROW;
        app.handle_key(key(KeyCode::Right));
        assert!(!app.hud);
        assert_eq!(app.preset, None);
        app.handle_key(key(KeyCode::Left));
        assert!(app.hud);
        app.handle_key(key(KeyCode::Enter));
        assert!(!app.hud);
        assert_eq!(app.preset, None);
        // Enter on non-HUD rows does nothing.
        app.selected = 1;
        assert_eq!(app.handle_key(key(KeyCode::Enter)), Action::None);
        assert!(!app.hud);
    }

    #[test]
    fn save_writes_config_and_shows_status_in_settings() {
        let (dir, path) = temp_path("save");
        let cfg = Config {
            seed: 555,
            ..Config::default()
        };
        // Large enough to show all 13 settings rows at once (preset + sliders + HUD).
        let mut app = App::new(&cfg, path.clone(), 80, 24);
        // `w` outside settings is ignored.
        assert_eq!(app.handle_key(key(KeyCode::Char('w'))), Action::None);
        assert!(!path.exists());

        app.handle_key(key(KeyCode::Char('s')));
        app.handle_key(key(KeyCode::Down)); // moon_size
        app.handle_key(key(KeyCode::Right));
        app.selected = 9; // glow
        app.handle_key(key(KeyCode::Right));
        app.selected = HUD_ROW;
        app.handle_key(key(KeyCode::Right)); // hud off

        let t_before = app.local_t;
        assert_eq!(app.handle_key(key(KeyCode::Char('w'))), Action::Redraw);
        assert_eq!(app.local_t, t_before);
        assert!(path.exists(), "w must write the config file");

        let status = app.status.clone().expect("status message");
        assert!(!status.error);
        assert_eq!(status.text, format!("saved to {}", path.display()));

        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded, app.snapshot());
        assert_eq!(loaded.seed, 555);
        assert_eq!(loaded.preset, "custom");
        assert!(!loaded.hud);
        assert!((loaded.scene.moon_size - 1.05).abs() < 1e-6);
        assert!((loaded.scene.glow - 1.05).abs() < 1e-6);
        assert_eq!((loaded.scene.width, loaded.scene.height), (80, 48));

        // The footer actually renders the status text.
        let text = cells_text(&app.render_cells());
        assert!(text.contains("saved to"), "status missing from overlay");
        assert!(text.contains("< Custom >"));

        // Closing the overlay clears the status; reopening starts clean.
        app.handle_key(key(KeyCode::Esc));
        assert!(app.status.is_none());
        app.handle_key(key(KeyCode::Char('s')));
        assert!(app.status.is_none());
        assert!(!cells_text(&app.render_cells()).contains("saved to"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_failure_is_reported_in_footer() {
        let (dir, _path) = temp_path("savefail");
        // Make the target path's parent a regular file so create_dir_all fails.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let bad_path = blocker.join("config.toml");
        let mut app = App::new(&Config::default(), bad_path, 40, 12);
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.handle_key(key(KeyCode::Char('w'))), Action::Redraw);
        let status = app.status.clone().expect("status message");
        assert!(status.error);
        assert!(
            status.text.starts_with("save failed: "),
            "status: {}",
            status.text
        );
        let text = cells_text(&app.render_cells());
        assert!(text.contains("save failed"), "failure status should render");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redraw_is_full_then_diff_and_reacts_to_overlays() {
        let mut app = app_with(30, 8);
        let first = app.redraw();
        assert!(!first.is_empty());
        assert!(
            app.redraw().is_empty(),
            "unchanged running frame emits nothing"
        );

        // Pausing changes the HUD and redraws immediately.
        app.handle_key(key(KeyCode::Char(' ')));
        let paused = app.redraw();
        assert!(!paused.is_empty());
        assert!(app.redraw().is_empty(), "paused idle frame emits nothing");

        // Opening settings paints the panel; closing restores the HUD row.
        let before = app.render_cells();
        app.handle_key(key(KeyCode::Char('s')));
        let bytes = app.redraw();
        assert!(!bytes.is_empty());
        assert!(String::from_utf8_lossy(&bytes).contains("settings"));
        let with_overlay = app.render_cells();
        assert!(cells_text(&with_overlay).contains("settings"));
        app.handle_key(key(KeyCode::Esc));
        let bytes = app.redraw();
        assert!(!bytes.is_empty());
        assert_eq!(app.render_cells(), before, "closing restores the scene+HUD");

        // Help overlay similarly.
        app.handle_key(key(KeyCode::Char('?')));
        let bytes = app.redraw();
        assert!(!bytes.is_empty());
        assert!(String::from_utf8_lossy(&bytes).contains("help"));
        app.handle_key(key(KeyCode::Esc));
        let _ = app.redraw();
        assert_eq!(app.render_cells(), before);
    }

    #[test]
    fn hud_is_drawn_only_when_enabled_and_no_overlay_open() {
        let (cols, rows) = (80u16, 10u16);
        let mut app = app_with(cols, rows);
        let text = cells_text(&app.render_cells());
        assert!(text.contains("moonmeadow seed 1337"));
        assert!(text.contains("t 0.0s"));
        assert!(text.contains("60 fps"));
        assert!(text.contains("s settings · ? help · q quit"));

        // Overlay open -> HUD row no longer shows the bar.
        app.handle_key(key(KeyCode::Char('s')));
        let text = cells_text(&app.render_cells());
        assert!(!text.contains("s settings · ? help · q quit"));
        // Toggle HUD off and close overlay -> no HUD on the last row.
        app.selected = HUD_ROW;
        app.handle_key(key(KeyCode::Right));
        app.handle_key(key(KeyCode::Esc));
        let cells = app.render_cells();
        let last_row_start = (rows as usize - 1) * cols as usize;
        let last_row: String = cells[last_row_start..last_row_start + cols as usize]
            .iter()
            .map(|c| c.ch)
            .collect();
        assert!(!last_row.contains("moonmeadow"));
        assert!(
            cells[last_row_start..last_row_start + cols as usize]
                .iter()
                .all(|c| c.bg != PANEL_BG)
        );

        // HUD off by config, then toggled on in settings.
        let cfg = Config {
            hud: false,
            ..Config::default()
        };
        let mut app = App::new(
            &cfg,
            PathBuf::from("/tmp/moonmeadow-app-test-unused.toml"),
            cols,
            rows,
        );
        assert!(!cells_text(&app.render_cells()).contains("moonmeadow seed"));
        app.handle_key(key(KeyCode::Char('s')));
        app.selected = HUD_ROW;
        app.handle_key(key(KeyCode::Left));
        app.handle_key(key(KeyCode::Esc));
        assert!(cells_text(&app.render_cells()).contains("moonmeadow seed"));
    }

    #[test]
    fn help_overlay_describes_scene_and_keys() {
        let mut app = app_with(80, 24);
        app.seed = 42;
        app.handle_key(key(KeyCode::Char('?')));
        let text = cells_text(&app.render_cells());
        for needle in [
            "moonmeadow",
            "help",
            "q / Ctrl+C",
            "quit",
            "pause / resume",
            "regrow the meadow",
            "new seed",
            "settings",
            "close overlay",
            "save config (in settings)",
            "seed 42",
            "preset Reference",
            "maturity ~6.0s",
        ] {
            assert!(text.contains(needle), "missing {needle:?}");
        }
    }

    #[test]
    fn resize_updates_geometry_and_forces_full_redraw() {
        let mut app = app_with(40, 12);
        let _ = app.redraw();
        assert!(app.redraw().is_empty());

        app.handle_resize(70, 20);
        assert_eq!((app.cols, app.rows), (70, 20));
        assert_eq!((app.scene.width, app.scene.height), (70, 40));
        assert_eq!((app.encoder.cols(), app.encoder.rows()), (70, 20));
        let bytes = app.redraw();
        assert!(!bytes.is_empty(), "resize must force a full redraw");
        assert!(bytes.starts_with(b"\x1b[?2026h\x1b[1;1H"));

        // Resizing while an overlay is open works and keeps the selection.
        app.handle_key(key(KeyCode::Char('s')));
        app.selected = 5;
        app.handle_resize(30, 9);
        let bytes = app.redraw();
        assert!(!bytes.is_empty());
        let text = cells_text(&app.render_cells());
        assert!(text.contains("moonmeadow"));
        assert!(text.contains("settings"));
        assert_eq!(app.selected, 5);
    }

    #[test]
    fn tiny_viewports_and_overlays_never_panic() {
        for (cols, rows) in [
            (0u16, 0u16),
            (1, 1),
            (2, 2),
            (3, 1),
            (1, 3),
            (20, 5),
            (40, 12),
            (200, 60),
        ] {
            for overlay_key in [None, Some('s'), Some('?')] {
                let cfg = Config::default();
                let mut app = App::new(&cfg, PathBuf::from("/tmp/x.toml"), cols, rows);
                if let Some(k) = overlay_key {
                    app.handle_key(key(KeyCode::Char(k)));
                }
                let cells = app.render_cells();
                assert_eq!(cells.len(), cols as usize * rows as usize);
                let bytes = app.redraw();
                assert_eq!(bytes.is_empty(), cols == 0 || rows == 0);
                // Moving around and adjusting in a tiny overlay stays safe too.
                if overlay_key == Some('s') {
                    app.handle_key(key(KeyCode::Down));
                    app.handle_key(key(KeyCode::Right));
                    app.handle_key(key(KeyCode::Down));
                    let _ = app.redraw();
                    app.handle_resize(1, 1);
                    let _ = app.redraw();
                }
            }
        }
    }

    #[test]
    fn resize_to_zero_and_back_is_safe() {
        let mut app = app_with(20, 5);
        let _ = app.redraw();
        app.handle_resize(0, 0);
        assert!(app.render_cells().is_empty());
        assert!(app.redraw().is_empty());
        app.handle_resize(20, 5);
        assert!(!app.redraw().is_empty());
    }

    #[test]
    fn snapshot_is_normalized_and_matches_saved_roundtrip() {
        let (dir, path) = temp_path("snapshot");
        let mut app = App::new(&Config::default(), path, 50, 15);
        app.handle_key(key(KeyCode::Char('s')));
        app.selected = 4; // grass_height
        app.handle_key(key(KeyCode::Right));
        let cfg = app.snapshot();
        assert_eq!(cfg.preset, "custom");
        let round = Config::from_toml(&cfg.to_toml()).unwrap();
        assert_eq!(round, cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_deadline_keeps_fixed_cadence_and_skips_missed_frames() {
        let interval = frame_interval(60);
        assert!(interval > Duration::ZERO);
        let t0 = Instant::now();

        // First frame schedules one interval after it finished.
        let d1 = next_deadline(None, interval, t0);
        assert_eq!(d1, t0 + interval);

        // A frame that finishes inside budget stays on the original deadline grid.
        let d2 = next_deadline(Some(d1), interval, d1 + Duration::from_millis(3));
        assert_eq!(d2, d1 + interval);

        // An early key-driven redraw does not shift the next deadline.
        assert_eq!(
            next_deadline(Some(d2), interval, d2 - Duration::from_millis(2)),
            d2
        );

        // Overrunning the deadline skips missed slots instead of bursting.
        let late = d1 + Duration::from_millis(40);
        let d3 = next_deadline(Some(d1), interval, late);
        assert!(d3 > late);
        assert!(d3 <= late + interval);
        assert_eq!((d3 - d1).as_nanos() % interval.as_nanos(), 0);
        assert_eq!(d3 - d1, interval * 3, "40 ms is 2.4 intervals -> slot 3");

        // A huge stall skips cleanly without panicking.
        let far = d1 + Duration::from_secs(3600);
        let d4 = next_deadline(Some(d1), interval, far);
        assert!(d4 > far);
        assert!(d4 <= far + interval);

        // Zero interval is degenerate but safe.
        assert_eq!(next_deadline(Some(d1), Duration::ZERO, t0), t0);
    }

    #[test]
    fn fixed_rate_schedule_holds_60_fps_grid_within_budget() {
        let interval = frame_interval(60);
        let work = Duration::from_millis(3); // render + terminal work inside budget
        let start = Instant::now();
        let mut due = next_deadline(None, interval, start + work);
        for _ in 0..600 {
            let after = due + work;
            let next = next_deadline(Some(due), interval, after);
            assert_eq!(
                next.duration_since(due),
                interval,
                "in-budget frames must stay exactly on the 60 Hz grid"
            );
            due = next;
        }
        // A single 20 ms overrun skips exactly one slot, then resumes 60 Hz.
        let after_overrun = due + Duration::from_millis(20);
        let skipped = next_deadline(Some(due), interval, after_overrun);
        assert_eq!(skipped.duration_since(due), interval * 2);
        let resumed = next_deadline(Some(skipped), interval, skipped + work);
        assert_eq!(resumed.duration_since(skipped), interval);
    }

    #[test]
    fn compose_into_matches_compose_and_reuses_buffer() {
        let mut app = app_with(40, 12);
        let frame = crate::render(1.5, app.seed, &app.scene);
        let expected = app.compose(&frame);
        let mut cells = Vec::new();
        app.compose_into(&mut cells, &frame);
        assert_eq!(cells, expected);
        let cap = cells.capacity();
        for _ in 0..3 {
            app.compose_into(&mut cells, &frame);
            assert_eq!(cells, expected);
            assert_eq!(cells.capacity(), cap);
        }
        // A smaller frame still yields exactly cols * rows cells in the same buffer.
        let small = crate::Frame::new(3, 2);
        app.compose_into(&mut cells, &small);
        assert_eq!(cells.len(), 40 * 12);
        assert_eq!(cells.capacity(), cap);
        // Zero-sized viewport clears the buffer.
        app.handle_resize(0, 0);
        app.compose_into(&mut cells, &small);
        assert!(cells.is_empty());
    }

    #[test]
    fn redraw_into_matches_redraw_and_reuses_buffers() {
        let mut a = app_with(48, 14);
        let mut b = app_with(48, 14);
        let mut cells: Vec<Cell> = Vec::new();
        let mut out: Vec<u8> = Vec::new();

        let mut saw_nonempty = 0;
        for step in 0..12 {
            let k = match step {
                2 => Some(key(KeyCode::Char('s'))),
                3 => Some(key(KeyCode::Right)),
                4 => Some(key(KeyCode::Down)),
                5 => Some(key(KeyCode::Right)),
                6 => Some(key(KeyCode::Char('?'))),
                7 => Some(key(KeyCode::Esc)),
                8 => Some(key(KeyCode::Char(' '))),
                _ => None,
            };
            if let Some(k) = k {
                a.handle_key(k);
                b.handle_key(k);
            }
            a.advance(0.05);
            b.advance(0.05);
            let changed = a.redraw_into(&mut cells, &mut out);
            let reference = b.redraw();
            assert_eq!(changed, !reference.is_empty(), "step {step}");
            assert_eq!(out, reference, "step {step}");
            if changed {
                saw_nonempty += 1;
            }
            if step == 9 {
                // Paused and unchanged: both emit nothing and clear the buffer.
                out.extend_from_slice(b"stale");
                assert!(!a.redraw_into(&mut cells, &mut out));
                assert!(out.is_empty());
                assert!(b.redraw().is_empty());
            }
        }
        assert!(saw_nonempty >= 8);

        // Unpause and confirm buffer capacity is reused across animated frames.
        a.handle_key(key(KeyCode::Char(' ')));
        b.handle_key(key(KeyCode::Char(' ')));
        let _ = a.redraw_into(&mut cells, &mut out);
        let _ = b.redraw();
        let cells_cap = cells.capacity();
        let out_cap = out.capacity();
        assert!(cells_cap >= 48 * 14);
        assert!(out_cap >= 48 * 14 * 12);
        for _ in 0..5 {
            a.advance(0.05);
            b.advance(0.05);
            let changed = a.redraw_into(&mut cells, &mut out);
            assert!(changed);
            assert_eq!(out, b.redraw());
            assert_eq!(cells.capacity(), cells_cap, "cell buffer reallocated");
            assert_eq!(out.capacity(), out_cap, "ANSI buffer reallocated");
        }
    }

    /// Slider adjustments must be reflected in the very next encoded frame.
    #[test]
    fn slider_change_is_visible_in_the_same_redraw_into_frame() {
        let mut app = app_with(80, 24);
        let mut cells = Vec::new();
        let mut out = Vec::new();
        let _ = app.redraw_into(&mut cells, &mut out);
        app.handle_key(key(KeyCode::Char('s')));
        app.handle_key(key(KeyCode::Down)); // moon size
        let _ = app.redraw_into(&mut cells, &mut out);
        app.handle_key(key(KeyCode::Right));
        assert!(app.redraw_into(&mut cells, &mut out));
        // The encoded diff must already carry the change ('1.00' -> '1.05').
        assert!(!out.is_empty());
        assert!(
            out.contains(&b'5'),
            "changed value digit emitted in same frame"
        );
        // The freshly composed frame shows the new value and custom label...
        let fresh = app.render_cells();
        let text = cells_text(&fresh);
        assert!(
            text.contains("1.05"),
            "new slider value renders immediately"
        );
        assert!(text.contains("< Custom >"));
        // ...and matches what the encoder now remembers as displayed.
        let mut probe = fresh;
        let mut probe_out = Vec::new();
        assert!(
            !app.encoder.encode_swap(&mut probe, &mut probe_out),
            "encoder previous grid must equal the freshly composed frame"
        );
    }

    fn timing_stats(mut samples: Vec<f64>) -> (f64, f64, f64) {
        samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        let p95 = samples[((samples.len() as f64 - 1.0) * 0.95).round() as usize];
        let max = *samples.last().unwrap();
        (mean, p95, max)
    }

    fn bench_terminal_side(cols: u16, rows: u16, settings: bool, frames: usize) {
        let cfg = Config {
            scene: Preset::Tempest.params(),
            ..Config::default()
        };
        let mut app = App::new(&cfg, PathBuf::from("/tmp/unused.toml"), cols, rows);
        app.overlay = if settings {
            Overlay::Settings
        } else {
            Overlay::None
        };
        app.hud = true;
        let mut cells: Vec<Cell> = Vec::new();
        let mut out: Vec<u8> = Vec::new();
        let mut scratch: Vec<Cell> = Vec::new();

        // Warm up: fills the reusable buffers and settles their capacity.
        for i in 0..8 {
            app.local_t = 8.0 + i as f32 / 60.0;
            if settings {
                app.selected = if i % 2 == 0 { 8 } else { 9 };
                app.scene.wind_bias = 0.30 + 0.05 * (i % 3) as f32;
                app.scene.glow = 0.8 + 0.1 * (i % 4) as f32;
            }
            let _ = app.redraw_into(&mut cells, &mut out);
        }

        let mut render_ms = Vec::with_capacity(frames);
        let mut compose_ms = Vec::with_capacity(frames);
        let mut convert_ms = Vec::with_capacity(frames);
        let mut overlay_ms = Vec::with_capacity(frames);
        let mut encode_ms = Vec::with_capacity(frames);
        let mut terminal_ms = Vec::with_capacity(frames);
        let mut bytes_total = 0usize;

        for i in 0..frames {
            app.local_t = 8.0 + i as f32 / 60.0;
            if settings {
                // Selection and slider values change every few frames while
                // the scene underneath keeps animating.
                app.selected = if (i / 12) % 2 == 0 { 8 } else { 9 };
                if app.selected == 8 {
                    app.scene.wind_bias = 0.20 + 0.05 * (i % 13) as f32;
                } else {
                    app.scene.glow = 0.4 + 0.05 * (i % 15) as f32;
                }
            }
            let t0 = Instant::now();
            let frame = crate::render(app.local_t, app.seed, &app.scene);
            render_ms.push(t0.elapsed().as_secs_f64() * 1e3);

            // Live pipeline: frame -> cells (convert + overlay/HUD) -> ANSI.
            let t1 = Instant::now();
            app.compose_into(&mut cells, &frame);
            let t_compose = t1.elapsed().as_secs_f64() * 1e3;
            let t2 = Instant::now();
            let changed = app.encoder.encode_swap(&mut cells, &mut out);
            let t_encode = t2.elapsed().as_secs_f64() * 1e3;
            assert!(changed);
            bytes_total += out.len();
            compose_ms.push(t_compose);
            encode_ms.push(t_encode);
            terminal_ms.push(t_compose + t_encode);

            // Breakdown measured separately on a reused scratch grid:
            // conversion and overlay/HUD drawing alone.
            let t3 = Instant::now();
            crate::term::frame_to_cells_into(&frame, &mut scratch);
            convert_ms.push(t3.elapsed().as_secs_f64() * 1e3);
            let t4 = Instant::now();
            app.draw_overlay(&mut scratch);
            overlay_ms.push(t4.elapsed().as_secs_f64() * 1e3);
        }

        let (r_mean, r_p95, _) = timing_stats(render_ms);
        let (c_mean, c_p95, _) = timing_stats(convert_ms);
        let (o_mean, o_p95, _) = timing_stats(overlay_ms);
        let (k_mean, k_p95, _) = timing_stats(encode_ms);
        let (p_mean, p_p95, p_max) = timing_stats(terminal_ms);
        let label = if settings {
            "settings overlay"
        } else {
            "scene + HUD"
        };
        println!(
            "{label:<17} {cols}x{rows} | render {r_mean:.2}/{r_p95:.2} ms | convert {c_mean:.3}/{c_p95:.3} | overlay {o_mean:.3}/{o_p95:.3} | compose {:.3}/{:.3} | encode {k_mean:.3}/{k_p95:.3} | terminal {p_mean:.3}/{p_p95:.3}/{p_max:.3} ms (mean/p95/max) | {:.0} B/frame",
            c_mean + o_mean,
            c_p95 + o_p95,
            bytes_total as f64 / frames as f64
        );
    }

    #[test]
    #[ignore = "timing check; run with: cargo test --release --lib perf_terminal_pipeline -- --ignored --nocapture"]
    fn perf_terminal_pipeline() {
        for (cols, rows) in [(160u16, 80u16), (220, 185), (240, 120)] {
            bench_terminal_side(cols, rows, false, 120);
            bench_terminal_side(cols, rows, true, 120);
        }
    }

    /// Small test helper so preset comparisons ignore frame dimensions.
    trait TapDims {
        fn tap_dims(self, width: u32, height: u32) -> Self;
    }
    impl TapDims for SceneParams {
        fn tap_dims(mut self, width: u32, height: u32) -> Self {
            self.width = width;
            self.height = height;
            self
        }
    }
}
