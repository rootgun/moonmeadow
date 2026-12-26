//! Persistent configuration (`~/.config/moonmeadow/config.toml`).
//!
//! Public API is fixed for tests; implementation is owned by the terminal
//! agent.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::params::{Preset, SceneParams};

pub const DEFAULT_SEED: u64 = 1337;
pub const DEFAULT_FPS: u32 = 60;
pub const MIN_FPS: u32 = 5;
pub const MAX_FPS: u32 = 240;

/// Application + scene configuration stored in `config.toml`.
///
/// ```toml
/// preset = "reference"
/// seed = 1337
/// fps = 60
/// hud = true
///
/// [scene]
/// moon_size = 1.0
/// # ... remaining SceneParams fields ...
/// ```
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub seed: u64,
    pub fps: u32,
    pub hud: bool,
    pub preset: String,
    pub scene: SceneParams,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            seed: DEFAULT_SEED,
            fps: DEFAULT_FPS,
            hud: true,
            preset: "reference".to_string(),
            scene: SceneParams::default(),
        }
    }
}

impl Config {
    /// Default config path: `$XDG_CONFIG_HOME/moonmeadow/config.toml` or
    /// `$HOME/.config/moonmeadow/config.toml`.
    pub fn path() -> PathBuf {
        let xdg = std::env::var_os("XDG_CONFIG_HOME");
        let home = std::env::var_os("HOME");
        default_path(xdg.as_deref(), home.as_deref())
    }

    /// Clamp/repair values in place (fps range, canonical preset string,
    /// scene params).
    pub fn normalize(&mut self) {
        self.fps = self.fps.clamp(MIN_FPS, MAX_FPS);
        let trimmed = self.preset.trim().to_ascii_lowercase();
        self.preset = if trimmed.is_empty() {
            "reference".to_string()
        } else if let Some(preset) = Preset::from_name(&trimmed) {
            preset.name().to_string()
        } else {
            trimmed
        };
        self.scene.normalize();
    }

    /// Parse a config from TOML. Missing keys use defaults. If the `[scene]`
    /// table is absent and `preset` names a built-in preset, that preset's
    /// scene is used. Unknown preset without an explicit `[scene]` is an
    /// error. The returned config is normalized.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))?;

        let mut cfg = Config {
            seed: raw.seed,
            fps: raw.fps,
            hud: raw.hud,
            preset: raw.preset,
            scene: SceneParams::default(),
        };

        match raw.scene {
            None => {
                let preset = Preset::from_name(&cfg.preset).ok_or_else(|| {
                    ConfigError::Invalid(format!(
                        "unknown preset {:?} without a [scene] table",
                        cfg.preset
                    ))
                })?;
                cfg.preset = preset.name().to_string();
                cfg.scene = preset.params();
            }
            Some(scene) => {
                cfg.scene = scene;
                let trimmed = cfg.preset.trim().to_ascii_lowercase();
                cfg.preset = if trimmed.is_empty() {
                    "custom".to_string()
                } else if let Some(preset) = Preset::from_name(&trimmed) {
                    preset.name().to_string()
                } else {
                    trimmed
                };
            }
        }

        cfg.normalize();
        Ok(cfg)
    }

    /// Serialize to pretty TOML (ending with a newline).
    pub fn to_toml(&self) -> String {
        // Serialize the normalized form so `from_toml(&cfg.to_toml())` always
        // round-trips back to `cfg.normalized()` (e.g. an empty preset becomes
        // "reference" rather than an explicit "custom" with a `[scene]`).
        let mut normalized = self.clone();
        normalized.normalize();
        let mut text = toml::to_string_pretty(&normalized).unwrap_or_default();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    }

    /// Load a config file. A missing file yields `Config::default()`; other
    /// I/O errors, malformed TOML and invalid presets are errors.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(ConfigError::Io(e)),
        }
    }

    /// Write the config as pretty TOML, creating parent directories.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(ConfigError::Io)?;
        }
        std::fs::write(path, self.to_toml()).map_err(ConfigError::Io)
    }
}

/// Raw shape used for parsing so we can tell whether `[scene]` and `preset`
/// were provided while still applying defaults for every missing key.
#[derive(Deserialize)]
#[serde(default)]
struct RawConfig {
    seed: u64,
    fps: u32,
    hud: bool,
    preset: String,
    scene: Option<SceneParams>,
}

impl Default for RawConfig {
    fn default() -> Self {
        Self {
            seed: DEFAULT_SEED,
            fps: DEFAULT_FPS,
            hud: true,
            preset: "reference".to_string(),
            scene: None,
        }
    }
}

fn default_path(xdg: Option<&std::ffi::OsStr>, home: Option<&std::ffi::OsStr>) -> PathBuf {
    if let Some(xdg) = xdg
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("moonmeadow").join("config.toml");
    }
    if let Some(home) = home
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("moonmeadow")
            .join("config.toml");
    }
    PathBuf::from(".config")
        .join("moonmeadow")
        .join("config.toml")
}

/// Errors from loading/parsing/saving configs.
#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    Parse(String),
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io(e) => write!(f, "config I/O error: {e}"),
            ConfigError::Parse(m) => write!(f, "invalid config: {m}"),
            ConfigError::Invalid(m) => write!(f, "invalid config: {m}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(value: std::io::Error) -> Self {
        ConfigError::Io(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_as_documented() {
        let cfg = Config::default();
        assert_eq!(cfg.seed, 1337);
        assert_eq!(cfg.fps, 60);
        assert!(cfg.hud);
        assert_eq!(cfg.preset, "reference");
        assert_eq!(cfg.scene, SceneParams::default());
        let mut normalized = Config::default();
        normalized.normalize();
        assert_eq!(normalized, cfg);
    }

    #[test]
    fn empty_toml_yields_defaults() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn partial_keys_use_defaults() {
        let cfg = Config::from_toml("seed = 99\nhud = false\n").unwrap();
        assert_eq!(cfg.seed, 99);
        assert_eq!(cfg.fps, 60);
        assert!(!cfg.hud);
        assert_eq!(cfg.preset, "reference");
        assert_eq!(cfg.scene, SceneParams::default());
    }

    #[test]
    fn preset_without_scene_resolves_builtin() {
        let cfg = Config::from_toml("preset = \" TeMpEsT \"\n").unwrap();
        assert_eq!(cfg.preset, "tempest");
        assert_eq!(cfg.scene, Preset::Tempest.params());

        let cfg = Config::from_toml("preset = \"default\"\n").unwrap();
        assert_eq!(cfg.preset, "reference");
        assert_eq!(cfg.scene, Preset::Reference.params());

        let cfg = Config::from_toml("preset = \"bloom\"\nseed = 7\n").unwrap();
        assert_eq!(cfg.preset, "bloom");
        assert_eq!(cfg.scene, Preset::Bloom.params());
        assert_eq!(cfg.seed, 7);
    }

    #[test]
    fn unknown_or_custom_preset_without_scene_is_invalid() {
        for text in [
            "preset = \"nope\"\n",
            "preset = \"custom\"\n",
            "preset = \"\"\n",
        ] {
            match Config::from_toml(text) {
                Err(ConfigError::Invalid(_)) => {}
                other => panic!("expected Invalid for {text:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn scene_table_is_used_and_partial_fields_default() {
        let cfg = Config::from_toml("preset = \"custom\"\n[scene]\ndensity = 1.75\n").unwrap();
        assert_eq!(cfg.preset, "custom");
        assert_eq!(cfg.scene.density, 1.75);
        assert_eq!(cfg.scene.moon_size, 1.0);
        assert_eq!(cfg.scene.width, 160);
        assert_eq!(cfg.scene.height, 80);

        // Missing preset with [scene] falls back to the default preset name.
        let cfg = Config::from_toml("[scene]\nglow = 0.5\n").unwrap();
        assert_eq!(cfg.preset, "reference");
        assert_eq!(cfg.scene.glow, 0.5);

        // Empty preset with [scene] is explicit custom.
        let cfg = Config::from_toml("preset = \"  \"\n[scene]\nglow = 0.5\n").unwrap();
        assert_eq!(cfg.preset, "custom");
        assert_eq!(cfg.scene.glow, 0.5);

        // Unknown preset with [scene] is kept lowercase; builtin aliases canonicalise.
        let cfg = Config::from_toml("preset = \" My Look \"\n[scene]\n").unwrap();
        assert_eq!(cfg.preset, "my look");
        let cfg = Config::from_toml("preset = \"Default\"\n[scene]\n").unwrap();
        assert_eq!(cfg.preset, "reference");
    }

    #[test]
    fn scene_values_and_fps_are_normalized_on_parse() {
        let text = "fps = 9999\n[scene]\ndensity = 100.0\nmoon_size = -3.0\nwidth = 99999\n";
        let cfg = Config::from_toml(text).unwrap();
        assert_eq!(cfg.fps, MAX_FPS);
        assert_eq!(cfg.scene.density, crate::params::RANGE_DENSITY.1);
        assert_eq!(cfg.scene.moon_size, crate::params::RANGE_MOON_SIZE.0);
        assert_eq!(cfg.scene.width, crate::params::MAX_DIMENSION);
    }

    #[test]
    fn normalize_clamps_and_canonicalises() {
        let mut cfg = Config {
            seed: 5,
            fps: 1,
            hud: false,
            preset: "  Breeze  ".to_string(),
            scene: {
                let mut s = SceneParams::default();
                s.glow = 99.0;
                s
            },
        };
        cfg.normalize();
        assert_eq!(cfg.fps, MIN_FPS);
        assert_eq!(cfg.preset, "breeze");
        assert_eq!(cfg.scene.glow, crate::params::RANGE_GLOW.1);

        cfg.fps = 100_000;
        cfg.preset = "   ".to_string();
        cfg.normalize();
        assert_eq!(cfg.fps, MAX_FPS);
        assert_eq!(cfg.preset, "reference");
    }

    #[test]
    fn malformed_toml_and_wrong_types_are_parse_errors() {
        for text in [
            "seed = ",
            "seed = \"abc\"\n",
            "fps = \"fast\"\n",
            "hud = 1\n",
            "preset = 42\n",
            "[scene]\ndensity = \"high\"\n",
            "this is not toml",
        ] {
            match Config::from_toml(text) {
                Err(ConfigError::Parse(_)) => {}
                other => panic!("expected Parse for {text:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn to_toml_is_pretty_and_roundtrips() {
        let cfg = Config {
            seed: 42,
            fps: 30,
            hud: false,
            preset: "custom".to_string(),
            scene: {
                let mut s = SceneParams::default();
                s.density = 1.5;
                s.wind_bias = -0.4;
                s
            },
        };
        let text = cfg.to_toml();
        assert!(
            text.ends_with('\n'),
            "to_toml must end with newline: {text:?}"
        );
        assert!(text.contains("seed = 42"));
        assert!(text.contains("fps = 30"));
        assert!(text.contains("hud = false"));
        assert!(text.contains("preset = \"custom\""));
        assert!(text.contains("[scene]"));
        assert!(text.contains("density = 1.5"));
        let back = Config::from_toml(&text).unwrap();
        let mut expected = cfg.clone();
        expected.normalize();
        assert_eq!(back, expected);
    }

    #[test]
    fn to_toml_roundtrip_holds_for_every_preset_and_dirty_values() {
        for preset in Preset::ALL {
            let cfg = Config {
                preset: preset.name().to_string(),
                scene: {
                    let mut s = preset.params();
                    s.width = 33;
                    s.height = 44;
                    s
                },
                ..Config::default()
            };
            let back = Config::from_toml(&cfg.to_toml()).unwrap();
            let mut expected = cfg.clone();
            expected.normalize();
            assert_eq!(back, expected, "roundtrip failed for {}", preset.name());
        }

        // Dirty config: empty preset, out-of-range fps/fields, non-finite floats.
        let dirty = Config {
            seed: 9,
            fps: 0,
            hud: true,
            preset: "   ".to_string(),
            scene: {
                let mut s = SceneParams::default();
                s.density = f32::NAN;
                s.glow = 123.0;
                s.width = 999_999;
                s
            },
        };
        let back = Config::from_toml(&dirty.to_toml()).unwrap();
        let mut expected = dirty.clone();
        expected.normalize();
        assert_eq!(back, expected);
    }

    #[test]
    fn preset_scene_roundtrip_via_full_config() {
        for preset in Preset::ALL {
            let mut cfg = Config::default();
            cfg.preset = preset.name().to_string();
            cfg.scene = preset.params();
            let back = Config::from_toml(&cfg.to_toml()).unwrap();
            assert_eq!(back, cfg);
        }
    }

    #[test]
    fn load_missing_file_returns_default() {
        let dir = temp_dir("missing");
        let path = dir.join("does_not_exist.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_reports_parse_invalid_and_io_errors() {
        let dir = temp_dir("errors");
        std::fs::create_dir_all(&dir).unwrap();

        let bad = dir.join("bad.toml");
        std::fs::write(&bad, "fps = ").unwrap();
        assert!(matches!(Config::load(&bad), Err(ConfigError::Parse(_))));

        let invalid = dir.join("invalid.toml");
        std::fs::write(&invalid, "preset = \"nope\"\n").unwrap();
        assert!(matches!(
            Config::load(&invalid),
            Err(ConfigError::Invalid(_))
        ));

        // A directory reads as an I/O error (not NotFound).
        assert!(matches!(Config::load(&dir), Err(ConfigError::Io(_))));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_creates_parents_and_load_reads_it_back() {
        let root = temp_dir("save");
        let path = root.join("nested").join("deeper").join("config.toml");
        let mut cfg = Config {
            seed: 77,
            fps: 24,
            hud: false,
            preset: "custom".to_string(),
            scene: {
                let mut s = SceneParams::default();
                s.bloom = 1.7;
                s
            },
        };
        cfg.normalize();
        cfg.save(&path).unwrap();
        assert!(path.exists());
        assert_eq!(Config::load(&path).unwrap(), cfg);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_reports_io_errors() {
        let root = temp_dir("save_err");
        std::fs::create_dir_all(&root).unwrap();
        // Writing where a directory exists is an I/O error.
        let err = Config::default().save(&root);
        assert!(matches!(err, Err(ConfigError::Io(_))));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn default_path_prefers_xdg_then_home_then_relative() {
        use std::ffi::OsStr;
        let p = default_path(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u")));
        assert_eq!(p, PathBuf::from("/xdg/moonmeadow/config.toml"));
        let p = default_path(Some(OsStr::new("")), Some(OsStr::new("/home/u")));
        assert_eq!(p, PathBuf::from("/home/u/.config/moonmeadow/config.toml"));
        let p = default_path(None, Some(OsStr::new("/home/u")));
        assert_eq!(p, PathBuf::from("/home/u/.config/moonmeadow/config.toml"));
        let p = default_path(Some(OsStr::new("")), None);
        assert_eq!(p, PathBuf::from(".config/moonmeadow/config.toml"));
        // The live `path()` agrees on the suffix.
        assert!(Config::path().ends_with("moonmeadow/config.toml"));
    }

    #[test]
    fn error_display_is_descriptive() {
        let io = ConfigError::Io(std::io::Error::other("boom"));
        assert!(io.to_string().contains("boom"));
        assert!(ConfigError::Parse("x".into()).to_string().contains('x'));
        assert!(ConfigError::Invalid("y".into()).to_string().contains('y'));
        let _: &dyn std::error::Error = &io;
    }

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "moonmeadow_config_test_{}_{}_{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
