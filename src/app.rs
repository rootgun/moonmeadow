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
use crate::term::{Cell, DiffEncoder, frame_to_cells};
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
        let frame = crate::render(self.local_t, self.seed, &self.scene);
        let cells = self.compose(&frame);
        if self.encoder.cols() != self.cols || self.encoder.rows() != self.rows {
            self.encoder.resize(self.cols, self.rows);
        }
        self.encoder.encode(&cells)
    }

    /// Convert `frame` to half-block cells sized exactly `cols × rows`, then
    /// paint the active overlay (or the HUD when no overlay is open).
    pub fn compose(&self, frame: &crate::Frame) -> Vec<Cell> {
        let cols = self.cols;
        let rows = self.rows;
        let want = cols as usize * rows as usize;
        let mut cells = frame_to_cells(frame);
        if cells.len() != want {
            cells.resize(want, Cell::blank(PANEL_BG));
        }
        match self.overlay {
            Overlay::None => {
                if self.hud {
                    ui::hud::draw(
                        &mut cells,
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
                    &mut cells,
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
                    &mut cells,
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
        cells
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

/// Run the live event loop. The caller must already hold a [`TerminalGuard`]
/// (`crate::term::TerminalGuard`).
///
/// Time advances from a real monotonic clock only while unpaused (each step
/// capped); frames are redrawn at most at the target fps, except that any key
/// that changes state triggers an immediate redraw. While paused the loop
/// polls with a 50 ms timeout and only redraws on state changes.
pub fn run(mut app: App) -> io::Result<()> {
    let mut dirty = true;
    let mut clear = false;
    let mut last_tick = Instant::now();
    let mut last_draw: Option<Instant> = None;

    loop {
        let interval = frame_interval(app.fps);
        let timeout = if app.paused {
            Duration::from_millis(50)
        } else {
            match last_draw {
                Some(t) => interval.saturating_sub(t.elapsed()),
                None => Duration::ZERO,
            }
        };

        let mut quit = false;
        if poll_event(timeout)? {
            let mut pending = vec![read_event()?];
            while poll_event(Duration::ZERO)? {
                pending.push(read_event()?);
            }
            for ev in pending {
                if apply_event(&mut app, ev, &mut dirty, &mut clear) {
                    quit = true;
                    break;
                }
            }
        }
        if quit {
            return Ok(());
        }

        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32();
        last_tick = now;
        app.advance(dt);

        let due = !app.paused && last_draw.is_none_or(|t| now.duration_since(t) >= interval);
        if dirty || due {
            let bytes = app.redraw();
            let mut out = io::stdout().lock();
            if clear {
                out.write_all(b"\x1b[2J")?;
                clear = false;
            }
            if !bytes.is_empty() {
                out.write_all(&bytes)?;
            }
            out.flush()?;
            drop(out);
            last_draw = Some(Instant::now());
            dirty = false;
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
