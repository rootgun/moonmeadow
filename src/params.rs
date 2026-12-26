//! Scene parameters and built-in presets.
//!
//! [`SceneParams`] is the complete, serializable input of the deterministic
//! scene function [`crate::render`]. It carries the frame size as well, because
//! the contract is `render(t, seed, &params) -> Frame` with no extra arguments.

use serde::{Deserialize, Serialize};

/// Default frame width in pixels (= terminal columns).
pub const DEFAULT_WIDTH: u32 = 160;
/// Default frame height in pixels (= 2 × terminal rows).
pub const DEFAULT_HEIGHT: u32 = 80;
/// Upper bound for either frame dimension (guards against accidental OOM).
pub const MAX_DIMENSION: u32 = 4096;

pub const RANGE_MOON_SIZE: (f32, f32) = (0.4, 2.0);
pub const RANGE_MOON_GLOW: (f32, f32) = (0.0, 2.5);
pub const RANGE_DENSITY: (f32, f32) = (0.25, 2.0);
pub const RANGE_GRASS_HEIGHT: (f32, f32) = (0.4, 2.0);
pub const RANGE_GROWTH_SPEED: (f32, f32) = (0.2, 4.0);
pub const RANGE_WIND_SWAY: (f32, f32) = (0.0, 2.5);
pub const RANGE_WIND_SPEED: (f32, f32) = (0.0, 3.0);
pub const RANGE_WIND_BIAS: (f32, f32) = (-1.0, 1.0);
pub const RANGE_GLOW: (f32, f32) = (0.0, 2.5);
pub const RANGE_BLOOM: (f32, f32) = (0.0, 2.5);
pub const RANGE_LIGHT_POOL: (f32, f32) = (0.0, 2.0);

/// Everything that defines the look of a moonmeadow frame.
///
/// `width` and `height` are frame pixels; a live terminal frame uses
/// `width = columns` and `height = 2 * rows`. Missing TOML keys fall back to
/// the defaults via `#[serde(default)]`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SceneParams {
    /// Frame width in pixels (= terminal columns).
    pub width: u32,
    /// Frame height in pixels (= terminal rows × 2).
    pub height: u32,
    /// Scale of both crescent moons (1.0 = reference composition).
    pub moon_size: f32,
    /// Strength of the red halo around the moons.
    pub moon_glow: f32,
    /// Grass blade density multiplier.
    pub density: f32,
    /// Grass blade height multiplier.
    pub grass_height: f32,
    /// Growth speed multiplier (time to maturity ≈ 6 s / growth_speed).
    pub growth_speed: f32,
    /// Wind bend amplitude multiplier.
    pub wind_sway: f32,
    /// Wind time scale multiplier.
    pub wind_speed: f32,
    /// Prevailing lean direction, -1 (left) ..= 1 (right).
    pub wind_bias: f32,
    /// Bioluminescence of blades and glowing tips.
    pub glow: f32,
    /// Post-process bloom strength.
    pub bloom: f32,
    /// Strength of the travelling pool of light across the field.
    pub light_pool: f32,
}

impl Default for SceneParams {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            moon_size: 1.0,
            moon_glow: 1.0,
            density: 1.0,
            grass_height: 1.0,
            growth_speed: 1.0,
            wind_sway: 1.0,
            wind_speed: 1.0,
            wind_bias: 0.3,
            glow: 1.0,
            bloom: 1.0,
            light_pool: 1.0,
        }
    }
}

fn clamp_finite(value: f32, range: (f32, f32), fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(range.0, range.1)
    } else {
        fallback
    }
}

impl SceneParams {
    /// Clamped, finite copy of these parameters.
    ///
    /// Non-finite floats fall back to the default value for that field;
    /// dimensions are capped at [`MAX_DIMENSION`] (zero stays zero and yields
    /// an empty frame).
    pub fn normalized(&self) -> Self {
        let d = Self::default();
        let mut p = self.clone();
        p.width = p.width.min(MAX_DIMENSION);
        p.height = p.height.min(MAX_DIMENSION);
        p.moon_size = clamp_finite(p.moon_size, RANGE_MOON_SIZE, d.moon_size);
        p.moon_glow = clamp_finite(p.moon_glow, RANGE_MOON_GLOW, d.moon_glow);
        p.density = clamp_finite(p.density, RANGE_DENSITY, d.density);
        p.grass_height = clamp_finite(p.grass_height, RANGE_GRASS_HEIGHT, d.grass_height);
        p.growth_speed = clamp_finite(p.growth_speed, RANGE_GROWTH_SPEED, d.growth_speed);
        p.wind_sway = clamp_finite(p.wind_sway, RANGE_WIND_SWAY, d.wind_sway);
        p.wind_speed = clamp_finite(p.wind_speed, RANGE_WIND_SPEED, d.wind_speed);
        p.wind_bias = clamp_finite(p.wind_bias, RANGE_WIND_BIAS, d.wind_bias);
        p.glow = clamp_finite(p.glow, RANGE_GLOW, d.glow);
        p.bloom = clamp_finite(p.bloom, RANGE_BLOOM, d.bloom);
        p.light_pool = clamp_finite(p.light_pool, RANGE_LIGHT_POOL, d.light_pool);
        p
    }

    /// Clamp this value in place (see [`SceneParams::normalized`]).
    pub fn normalize(&mut self) {
        *self = self.normalized();
    }

    /// Copy of these parameters with `preset`'s visual values applied.
    /// Frame dimensions are preserved.
    pub fn with_preset(mut self, preset: Preset) -> Self {
        preset.apply(&mut self);
        self
    }

    /// A preset with the default frame size.
    pub fn from_preset(preset: Preset) -> Self {
        preset.params()
    }
}

/// Built-in looks. Each preset sets the visual fields and preserves the
/// frame dimensions when applied to existing parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Default look, matched to the reference clip.
    #[default]
    Reference,
    /// Gentle wind, slower growth, softer bloom.
    Breeze,
    /// Strong fast gusts and stronger growth.
    Tempest,
    /// Bigger, brighter moons and heavy bioluminescent bloom.
    Bloom,
}

impl Preset {
    /// All presets in cycle order.
    pub const ALL: [Preset; 4] = [
        Preset::Reference,
        Preset::Breeze,
        Preset::Tempest,
        Preset::Bloom,
    ];

    /// Canonical lowercase name used in configs and on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            Preset::Reference => "reference",
            Preset::Breeze => "breeze",
            Preset::Tempest => "tempest",
            Preset::Bloom => "bloom",
        }
    }

    /// Human-readable title for the settings overlay.
    pub const fn label(self) -> &'static str {
        match self {
            Preset::Reference => "Reference",
            Preset::Breeze => "Breeze",
            Preset::Tempest => "Tempest",
            Preset::Bloom => "Bloom",
        }
    }

    /// Parse a preset name (case-insensitive; `"default"` aliases `reference`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "reference" | "default" => Some(Preset::Reference),
            "breeze" => Some(Preset::Breeze),
            "tempest" => Some(Preset::Tempest),
            "bloom" => Some(Preset::Bloom),
            _ => None,
        }
    }

    /// Next preset in [`Preset::ALL`] order (wraps).
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// Previous preset in [`Preset::ALL`] order (wraps).
    pub fn prev(self) -> Self {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    /// Apply this preset's visual fields, preserving `params.width` and
    /// `params.height`.
    pub fn apply(self, params: &mut SceneParams) {
        let width = params.width;
        let height = params.height;
        let mut p = SceneParams::default();
        match self {
            Preset::Reference => {}
            Preset::Breeze => {
                p.moon_size = 1.05;
                p.moon_glow = 0.9;
                p.growth_speed = 0.75;
                p.wind_sway = 0.55;
                p.wind_speed = 0.55;
                p.wind_bias = 0.15;
                p.glow = 0.9;
                p.bloom = 1.1;
                p.light_pool = 0.5;
            }
            Preset::Tempest => {
                p.moon_size = 0.92;
                p.moon_glow = 1.15;
                p.density = 1.15;
                p.grass_height = 1.08;
                p.growth_speed = 1.35;
                p.wind_sway = 1.95;
                p.wind_speed = 1.9;
                p.wind_bias = 0.65;
                p.glow = 1.15;
                p.bloom = 1.0;
                p.light_pool = 1.4;
            }
            Preset::Bloom => {
                p.moon_size = 1.25;
                p.moon_glow = 1.8;
                p.density = 1.25;
                p.grass_height = 1.05;
                p.growth_speed = 1.1;
                p.wind_sway = 0.85;
                p.wind_speed = 0.8;
                p.wind_bias = 0.25;
                p.glow = 1.55;
                p.bloom = 1.9;
                p.light_pool = 1.1;
            }
        }
        p.width = width;
        p.height = height;
        *params = p;
    }

    /// A fresh parameter set with the default frame size.
    pub fn params(self) -> SceneParams {
        let mut p = SceneParams::default();
        self.apply(&mut p);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_reference_contract() {
        let p = SceneParams::default();
        assert_eq!(p.width, DEFAULT_WIDTH);
        assert_eq!(p.height, DEFAULT_HEIGHT);
        assert_eq!(p, Preset::Reference.params());
        assert_eq!(p.normalized(), p);
    }

    #[test]
    fn preset_names_roundtrip_and_alias() {
        for preset in Preset::ALL {
            assert_eq!(Preset::from_name(preset.name()), Some(preset));
            assert_eq!(
                Preset::from_name(&preset.name().to_uppercase()),
                Some(preset)
            );
        }
        assert_eq!(Preset::from_name(" Default "), Some(Preset::Reference));
        assert_eq!(Preset::from_name("nope"), None);
        assert_eq!(Preset::Reference.prev().next(), Preset::Reference);
    }

    #[test]
    fn presets_differ_and_preserve_dimensions() {
        let mut p = SceneParams {
            width: 33,
            height: 44,
            ..SceneParams::default()
        };
        let mut seen = Vec::new();
        for preset in Preset::ALL {
            preset.apply(&mut p);
            assert_eq!((p.width, p.height), (33, 44));
            assert_eq!(p.normalized(), p);
            seen.push((p.moon_size, p.wind_sway, p.glow, p.bloom));
        }
        assert_ne!(seen[0], seen[1]);
        assert_ne!(seen[1], seen[2]);
        assert_ne!(seen[2], seen[3]);
        let bloom = SceneParams {
            width: 33,
            height: 44,
            ..Preset::Bloom.params()
        };
        assert_eq!(p, bloom);
    }

    #[test]
    fn normalization_clamps_and_sanitizes() {
        let p = SceneParams {
            width: 99_999,
            height: 0,
            moon_size: 100.0,
            density: f32::NAN,
            wind_bias: f32::NEG_INFINITY,
            glow: -5.0,
            bloom: f32::INFINITY,
            ..SceneParams::default()
        };
        let n = p.normalized();
        assert_eq!(n.width, MAX_DIMENSION);
        assert_eq!(n.height, 0);
        assert_eq!(n.moon_size, RANGE_MOON_SIZE.1);
        assert_eq!(n.density, SceneParams::default().density);
        assert_eq!(n.wind_bias, SceneParams::default().wind_bias);
        assert_eq!(n.glow, RANGE_GLOW.0);
        assert_eq!(n.bloom, SceneParams::default().bloom);
        let mut m = n.clone();
        m.normalize();
        assert_eq!(m, n);
        assert_eq!(n, n.normalized());
    }
}
