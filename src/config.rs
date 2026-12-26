//! Persistent configuration (`~/.config/moonmeadow/config.toml`).
//!
//! Public API is fixed for tests; implementation is owned by the terminal
//! agent.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::params::SceneParams;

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
        todo!("terminal agent")
    }

    /// Clamp/repair values in place (fps range, canonical preset string,
    /// scene params).
    pub fn normalize(&mut self) {
        todo!("terminal agent")
    }

    /// Parse a config from TOML. Missing keys use defaults. If the `[scene]`
    /// table is absent and `preset` names a built-in preset, that preset's
    /// scene is used. Unknown preset without an explicit `[scene]` is an
    /// error. The returned config is normalized.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let _ = text;
        todo!("terminal agent")
    }

    /// Serialize to pretty TOML (ending with a newline).
    pub fn to_toml(&self) -> String {
        todo!("terminal agent")
    }

    /// Load a config file. A missing file yields `Config::default()`; other
    /// I/O errors, malformed TOML and invalid presets are errors.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let _ = path;
        todo!("terminal agent")
    }

    /// Write the config as pretty TOML, creating parent directories.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let _ = path;
        todo!("terminal agent")
    }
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
