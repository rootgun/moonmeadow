//! Config parsing, normalisation, persistence and error classification tests.

mod common;

use std::fs;

use common::TempDir;
use moonmeadow::config::{Config, ConfigError, DEFAULT_FPS, DEFAULT_SEED, MAX_FPS, MIN_FPS};
use moonmeadow::params::{MAX_DIMENSION, RANGE_BLOOM, RANGE_DENSITY, RANGE_MOON_SIZE};
use moonmeadow::{Preset, SceneParams};

#[test]
fn defaults_match_contract() {
    assert_eq!(DEFAULT_SEED, 1337);
    assert_eq!(DEFAULT_FPS, 60);
    assert_eq!(MIN_FPS, 5);
    assert_eq!(MAX_FPS, 240);

    let cfg = Config::default();
    assert_eq!(cfg.seed, 1337);
    assert_eq!(cfg.fps, 60);
    assert!(cfg.hud);
    assert_eq!(cfg.preset, "reference");
    assert_eq!(cfg.scene, SceneParams::default());
}

#[test]
fn partial_toml_uses_defaults_for_missing_keys() {
    let empty = Config::from_toml("").expect("empty TOML should use all defaults");
    assert_eq!(empty, Config::default());

    let cfg = Config::from_toml("seed = 99\nhud = false\nfps = 30\n").expect("partial TOML");
    assert_eq!(cfg.seed, 99);
    assert_eq!(cfg.fps, 30);
    assert!(!cfg.hud);
    assert_eq!(cfg.preset, "reference");
    assert_eq!(cfg.scene, SceneParams::default());
}

#[test]
fn preset_without_scene_selects_that_presets_scene() {
    for preset in Preset::ALL {
        let text = format!("preset = \"{}\"\n", preset.name());
        let cfg = Config::from_toml(&text).unwrap_or_else(|e| panic!("{text:?} failed: {e}"));
        assert_eq!(cfg.preset, preset.name());
        assert_eq!(
            cfg.scene,
            preset.params(),
            "missing [scene] with preset {:?} must use Preset::params()",
            preset
        );
        assert_eq!(cfg.seed, DEFAULT_SEED);
        assert_eq!(cfg.fps, DEFAULT_FPS);
        assert!(cfg.hud);
    }

    // Preset names are normalised (trim + lowercase) before lookup.
    let cfg = Config::from_toml("preset = \"  TeMpEsT \"\n").expect("mixed-case preset");
    assert_eq!(cfg.preset, "tempest");
    assert_eq!(cfg.scene, Preset::Tempest.params());
}

#[test]
fn explicit_scene_overrides_preset_and_keeps_scene_field_defaults() {
    let text = "preset = \"tempest\"\n[scene]\ndensity = 0.8\nmoon_size = 0.5\n";
    let cfg = Config::from_toml(text).expect("explicit partial scene");
    assert_eq!(cfg.preset, "tempest");
    let expected = SceneParams {
        density: 0.8,
        moon_size: 0.5,
        ..SceneParams::default()
    };
    assert_eq!(cfg.scene, expected);
    // Missing scene fields come from SceneParams::default(), not Tempest.
    assert_eq!(cfg.scene.wind_sway, SceneParams::default().wind_sway);
    assert_eq!(cfg.scene.growth_speed, SceneParams::default().growth_speed);
    assert_eq!(cfg.scene.width, SceneParams::default().width);
    assert_eq!(cfg.scene.height, SceneParams::default().height);

    // An explicitly present but empty [scene] table also overrides the preset
    // with the default scene.
    let empty_scene =
        Config::from_toml("preset = \"tempest\"\n[scene]\n").expect("explicit empty [scene] table");
    assert_eq!(empty_scene.preset, "tempest");
    assert_eq!(empty_scene.scene, SceneParams::default());

    // Explicit partial scene can override dimensions and arbitrary fields.
    let dims = Config::from_toml(
        "preset = \"bloom\"\n[scene]\nwidth = 42\nheight = 24\nglow = 2.0\nlight_pool = 0.25\n",
    )
    .expect("partial scene with dims");
    assert_eq!(dims.preset, "bloom");
    let expected_dims = SceneParams {
        width: 42,
        height: 24,
        glow: 2.0,
        light_pool: 0.25,
        ..SceneParams::default()
    };
    assert_eq!(dims.scene, expected_dims);
}

#[test]
fn unknown_preset_without_scene_is_invalid() {
    for text in ["preset = \"nope\"\n", "seed = 5\npreset = \"storm\"\n"] {
        match Config::from_toml(text) {
            Err(ConfigError::Invalid(msg)) => {
                assert!(!msg.is_empty(), "Invalid error should carry a message");
            }
            Err(other) => {
                panic!("unknown preset {text:?} must be ConfigError::Invalid, got {other:?}")
            }
            Ok(cfg) => panic!(
                "unknown preset {text:?} must fail, got preset={:?}",
                cfg.preset
            ),
        }
    }
}

#[test]
fn unknown_preset_with_explicit_scene_is_allowed_and_uses_explicit_scene() {
    // The brief only makes an unknown preset an error when [scene] is absent;
    // an explicit scene fully determines the look.
    let cfg = Config::from_toml("preset = \"custom-look\"\n[scene]\ndensity = 0.7\n")
        .expect("explicit [scene] should override an unknown preset label");
    let expected = SceneParams {
        density: 0.7,
        ..SceneParams::default()
    };
    assert_eq!(cfg.scene, expected);
}

#[test]
fn malformed_toml_is_a_parse_error() {
    for bad in [
        "seed = [\n",
        "[scene\n",
        "density = \n",
        "= 12\n",
        "preset = \"unterminated\n",
    ] {
        match Config::from_toml(bad) {
            Err(ConfigError::Parse(msg)) => {
                assert!(!msg.is_empty(), "Parse error should carry a message");
            }
            Err(other) => {
                panic!("malformed TOML {bad:?} must be ConfigError::Parse, got {other:?}")
            }
            Ok(cfg) => panic!("malformed TOML {bad:?} must fail, parsed {cfg:?}"),
        }
    }
}

#[test]
fn normalize_clamps_fps_lowercases_preset_and_normalises_scene() {
    let scene = SceneParams {
        width: MAX_DIMENSION + 100,
        height: 10,
        density: 99.0,
        moon_size: -2.0,
        bloom: f32::NAN,
        glow: -5.0,
        ..SceneParams::default()
    };
    let expected_scene = scene.normalized();
    let mut cfg = Config {
        fps: 0,
        preset: "  TeMpEsT \n".to_string(),
        scene,
        ..Config::default()
    };
    cfg.normalize();

    assert_eq!(cfg.fps, 5);
    assert_eq!(cfg.preset, "tempest");
    assert_eq!(cfg.scene, expected_scene);
    assert_eq!(cfg.scene.width, MAX_DIMENSION);
    assert_eq!(cfg.scene.density, RANGE_DENSITY.1);
    assert_eq!(cfg.scene.moon_size, RANGE_MOON_SIZE.0);
    assert_eq!(cfg.scene.bloom, SceneParams::default().bloom);
    assert_eq!(cfg.scene.glow, 0.0);
    // normalize() must not re-apply the preset's visual fields.
    assert_eq!(cfg.scene.wind_sway, SceneParams::default().wind_sway);

    let mut high = Config {
        fps: 1000,
        ..Config::default()
    };
    high.normalize();
    assert_eq!(high.fps, MAX_FPS);

    let mut mid = Config {
        fps: 144,
        ..Config::default()
    };
    mid.normalize();
    assert_eq!(mid.fps, 144);

    for blank in ["", "   ", "\t\n "] {
        let mut c = Config {
            preset: blank.to_string(),
            ..Config::default()
        };
        c.normalize();
        assert_eq!(
            c.preset, "reference",
            "blank preset {blank:?} should normalise to reference"
        );
    }
}

#[test]
fn from_toml_returns_a_normalized_config() {
    let cfg = Config::from_toml("fps = 1\npreset = \" BLOOM \"\n")
        .expect("out-of-range fps is clamped, preset trimmed/lowercased");
    assert_eq!(cfg.fps, 5);
    assert_eq!(cfg.preset, "bloom");
    assert_eq!(cfg.scene, Preset::Bloom.params());

    let cfg = Config::from_toml("fps = 65535\n[scene]\ndensity = 50.0\nbloom = -3.0\n")
        .expect("explicit scene values are clamped");
    assert_eq!(cfg.fps, 240);
    assert_eq!(cfg.preset, "reference");
    assert_eq!(cfg.scene.density, RANGE_DENSITY.1);
    assert_eq!(cfg.scene.bloom, RANGE_BLOOM.0);
    assert_eq!(cfg.scene.width, SceneParams::default().width);

    // TOML floats can spell NaN/inf; normalization replaces them with defaults
    // and clamps finite out-of-range values.
    let cfg = Config::from_toml("[scene]\nmoon_size = nan\ndensity = inf\nwind_bias = -inf\n")
        .expect("non-finite TOML floats normalise");
    assert_eq!(cfg.scene, SceneParams::default());
}

#[test]
fn toml_roundtrip_for_default_and_custom_configs() {
    let default = Config::default();
    let default_text = default.to_toml();
    assert!(
        default_text.ends_with('\n'),
        "to_toml must end with a newline, got {default_text:?}"
    );
    assert_eq!(
        Config::from_toml(&default_text).expect("default roundtrip"),
        default
    );

    let mut custom = Config {
        seed: 0xDEAD_BEEF_CAFE_BABE,
        fps: 144,
        hud: false,
        preset: "tempest".to_string(),
        scene: Preset::Tempest.params(),
    };
    custom.scene.width = 33;
    custom.scene.height = 17;
    custom.scene.moon_size = 1.5;
    custom.scene.density = 0.75;
    custom.scene.grass_height = 1.25;
    custom.scene.growth_speed = 0.5;
    custom.scene.wind_sway = 1.75;
    custom.scene.wind_speed = 2.25;
    custom.scene.wind_bias = -0.5;
    custom.scene.glow = 0.75;
    custom.scene.bloom = 1.25;
    custom.scene.light_pool = 1.5;
    custom.normalize();

    let text = custom.to_toml();
    assert!(
        text.ends_with('\n'),
        "to_toml must end with a newline, got {text:?}"
    );
    let reparsed = Config::from_toml(&text).expect("custom TOML must parse");
    assert_eq!(reparsed, custom);

    // Every preset's canonical config round-trips without falling back to a
    // different preset scene.
    for preset in Preset::ALL {
        let cfg = Config {
            preset: preset.name().to_string(),
            scene: preset.params(),
            ..Config::default()
        };
        let text = cfg.to_toml();
        assert_eq!(Config::from_toml(&text).unwrap(), cfg);
    }
}

#[test]
fn load_missing_file_returns_defaults_without_creating_anything() {
    let td = TempDir::new("config_missing");
    let direct = td.join("does-not-exist.toml");
    let cfg = Config::load(&direct).expect("missing config file must use defaults");
    assert_eq!(cfg, Config::default());
    assert!(!direct.exists(), "load(missing) must not create the file");

    let nested = td.join("no/such/parent/config.toml");
    let cfg = Config::load(&nested).expect("missing nested config file must use defaults");
    assert_eq!(cfg, Config::default());
    assert!(!nested.exists());
    assert!(
        !nested.parent().unwrap().exists(),
        "load(missing) must not create parent directories"
    );
}

#[test]
fn save_creates_parent_directories_and_load_roundtrips() {
    let td = TempDir::new("config_save");
    let path = td.join("deep/nested/dir/config.toml");
    assert!(!path.exists());

    let mut cfg = Config {
        seed: 424242,
        fps: 120,
        hud: false,
        preset: "breeze".to_string(),
        scene: SceneParams {
            width: 101,
            height: 50,
            density: 1.1,
            ..Preset::Breeze.params()
        },
    };
    cfg.normalize();
    assert_eq!((cfg.scene.width, cfg.scene.height), (101, 50));
    assert_eq!(cfg.scene.wind_sway, Preset::Breeze.params().wind_sway);

    cfg.save(&path)
        .expect("save must create parent directories");
    assert!(path.exists(), "save did not create {}", path.display());
    assert!(path.is_file());
    let on_disk = fs::read_to_string(&path).expect("saved config readable");
    assert_eq!(on_disk, cfg.to_toml());
    assert!(on_disk.ends_with('\n'));

    let loaded = Config::load(&path).expect("load saved config");
    assert_eq!(loaded, cfg);

    // Saving again overwrites cleanly and still round-trips.
    cfg.seed = 7;
    cfg.preset = "reference".to_string();
    cfg.scene = SceneParams::default();
    cfg.normalize();
    cfg.save(&path).expect("overwrite save");
    assert_eq!(Config::load(&path).expect("load overwritten config"), cfg);
}

#[test]
fn load_invalid_file_returns_parse_or_invalid_errors() {
    let td = TempDir::new("config_invalid");

    let malformed = td.join("malformed.toml");
    fs::write(&malformed, "seed = [\n").unwrap();
    match Config::load(&malformed) {
        Err(ConfigError::Parse(_)) => {}
        other => panic!("malformed config load must be Parse error, got {other:?}"),
    }

    let unknown_preset = td.join("unknown.toml");
    fs::write(&unknown_preset, "preset = \"nope\"\n").unwrap();
    match Config::load(&unknown_preset) {
        Err(ConfigError::Invalid(_)) => {}
        other => panic!("unknown preset config load must be Invalid error, got {other:?}"),
    }

    // Parsing errors render a readable message.
    let err = Config::load(&malformed).unwrap_err();
    assert!(!err.to_string().trim().is_empty());
}
