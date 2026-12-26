//! Procedural night-meadow scene.
//!
//! This module is pure: it only touches its arguments and returns a [`Frame`].
//! No terminal I/O, no clock, no randomness beyond the deterministic PRNG
//! seeded from `seed`.
//!
//! Pipeline: render stars + meadow additively in linear light into a
//! supersampled HDR buffer, resolve to output resolution, add a two-scale
//! bright-pass bloom, composite the twin crescent moons (analytically
//! anti-aliased SDF + explicit halo), then filmic tonemap + sRGB encode with
//! hash dithering.

mod grass;
mod moon;
mod noise;
mod post;
mod rng;

use crate::frame::Frame;
use crate::params::SceneParams;

/// Upper bound of output pixels that still get 2x2 supersampling.
const SUPERSAMPLE_PIXEL_LIMIT: u64 = 120_000;

/// Render the scene at local time `t` seconds.
///
/// CONTRACT: exact `params.width × params.height` (capped at
/// `MAX_DIMENSION`); deterministic in `(t, seed, params)`; empty frame for
/// zero dimensions.
pub fn render(t: f32, seed: u64, params: &SceneParams) -> Frame {
    let p = params.normalized();
    let w = p.width;
    let h = p.height;
    if w == 0 || h == 0 {
        return Frame::new(w, h);
    }
    // Non-finite times are treated as the planted state for growth and as
    // phase zero for cyclic motion; everything downstream stays finite.
    let t = if t.is_finite() { t } else { 0.0 };

    let pixels = (w as u64).saturating_mul(h as u64);
    let s: usize = if pixels <= SUPERSAMPLE_PIXEL_LIMIT {
        2
    } else {
        1
    };
    let iw = w as usize * s;
    let ih = h as usize * s;

    let mut hdr = vec![0.0f32; iw * ih * 3];
    grass::draw_blades(&mut hdr, iw, ih, t, seed, &p);
    let mut lin = post::resolve(&hdr, w as usize, h as usize, s);
    drop(hdr);

    // Sky, fibrous canopy, turf and haze are evaluated at output resolution.
    moon::draw_stars(&mut lin, w as usize, h as usize, t, seed);
    grass::draw_canopy(&mut lin, w as usize, h as usize, t, seed, &p);

    post::add_bloom(&mut lin, w as usize, h as usize, p.bloom);
    moon::add_moons(&mut lin, w as usize, h as usize, t, &p);
    post::tonemap_to_frame(&lin, w, h, seed)
}

/// Mean grass growth factor at time `t`: `0.0` at `t = 0`, monotonically
/// non-decreasing, `1.0` once the meadow has matured (≈ 6 s / growth_speed).
///
/// This is the mean of the same per-blade growth function [`render`] uses,
/// averaged over the blade delay/duration distribution.
pub fn growth_coverage(t: f32, params: &SceneParams) -> f32 {
    let p = params.normalized();
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    grass::coverage_at(grass::growth_time(t, &p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rgb;
    use crate::params::{Preset, RANGE_GRASS_HEIGHT, RANGE_MOON_GLOW};

    fn params_wh(w: u32, h: u32) -> SceneParams {
        SceneParams {
            width: w,
            height: h,
            ..SceneParams::default()
        }
    }

    fn mean_rgb(f: &Frame) -> [f64; 3] {
        let n = f.pixels().len().max(1) as f64;
        let mut acc = [0.0f64; 3];
        for p in f.pixels() {
            acc[0] += p.r as f64;
            acc[1] += p.g as f64;
            acc[2] += p.b as f64;
        }
        [acc[0] / n, acc[1] / n, acc[2] / n]
    }

    #[test]
    fn render_is_deterministic() {
        let p = SceneParams::default();
        for &t in &[0.0f32, 0.6, 2.5, 8.0] {
            let a = render(t, 12345, &p);
            let b = render(t, 12345, &p);
            assert_eq!(a, b, "render not deterministic at t={t}");
            let c = render(t, 999, &p);
            assert_eq!(a.width(), c.width());
            assert_eq!(a.height(), c.height());
        }
        // Different seeds should change the image.
        assert_ne!(render(8.0, 1, &p), render(8.0, 2, &p));
    }

    #[test]
    fn sizes_zero_tiny_and_odd_are_safe() {
        for &(w, h) in &[
            (0u32, 0u32),
            (0, 10),
            (10, 0),
            (1, 1),
            (16, 9),
            (33, 17),
            (3, 200),
        ] {
            let p = params_wh(w, h);
            let f = render(8.0, 7, &p);
            assert_eq!((f.width(), f.height()), (w, h));
            assert_eq!(f.pixel_count(), (w as usize) * (h as usize));
        }
    }

    #[test]
    fn huge_dimensions_are_capped() {
        let p = SceneParams {
            width: 99_999,
            height: 0,
            ..SceneParams::default()
        };
        let f = render(8.0, 7, &p);
        assert_eq!(f.width(), crate::params::MAX_DIMENSION);
        assert_eq!(f.height(), 0);
        assert!(f.is_empty());
    }

    #[test]
    fn large_frame_without_supersampling_renders() {
        // 450x300 = 135k px > the supersampling threshold, so this exercises
        // the 1x resolve path as well.
        let p = params_wh(450, 300);
        let f = render(8.0, 7, &p);
        assert_eq!((f.width(), f.height()), (450, 300));
        let m = mean_rgb(&f);
        assert!(m[1] > 12.0 && m[1] < 140.0, "mean green {m:?}");
        assert_eq!(f.pixel(0, 0), Rgb::BLACK);
    }

    #[test]
    fn negative_huge_and_nonfinite_time_are_safe() {
        let p = params_wh(48, 24);
        let base = render(8.0, 5, &p);
        for &t in &[
            -0.0f32,
            -1.0,
            -1.0e6,
            1.0e6,
            3.0e38,
            -3.0e38,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let f = render(t, 5, &p);
            assert_eq!((f.width(), f.height()), (48, 24));
            assert_ne!(f, base, "frame should not be identical at t={t}");
            assert!(f.pixels().iter().any(|px| px.g > 0 || px.r > 0));
        }
    }

    #[test]
    fn coverage_curve_contract() {
        let p = SceneParams::default();
        assert_eq!(growth_coverage(0.0, &p), 0.0);
        assert_eq!(growth_coverage(-2.0, &p), 0.0);
        assert_eq!(growth_coverage(f32::NAN, &p), 0.0);
        let mut prev = 0.0f32;
        for i in 0..=40 {
            let t = i as f32 * 0.25;
            let c = growth_coverage(t, &p);
            assert!(
                (0.0..=1.0).contains(&c),
                "coverage out of range at t={t}: {c}"
            );
            assert!(c >= prev, "coverage decreased at t={t}: {} < {prev}", c);
            prev = c;
        }
        assert!(growth_coverage(8.0, &p) >= 0.98);
        assert_eq!(growth_coverage(100.0, &p), 1.0);
        // Growth speed scales time.
        let mut fast = p.clone();
        fast.growth_speed = 2.0;
        let mut slow = p.clone();
        slow.growth_speed = 0.5;
        for &t in &[0.5f32, 1.0, 2.0, 3.0] {
            let a = growth_coverage(t, &slow);
            let b = growth_coverage(t, &p);
            let c = growth_coverage(t, &fast);
            assert!(
                a <= b + 1e-6 && b <= c + 1e-6,
                "growth_speed ordering at t={t}: {a} {b} {c}"
            );
        }
        // Zero-coverage start, mid-growth progress, full maturity.
        assert_eq!(growth_coverage(0.01, &p), 0.0);
        let mid = growth_coverage(2.5, &p);
        assert!(mid > 0.3 && mid < 0.7, "mid coverage {mid}");
        assert_eq!(growth_coverage(6.0, &p), 1.0);
        assert_eq!(growth_coverage(100.0, &p), 1.0);
        // Normalization of bad params: NaN growth speed falls back to default.
        let bad = SceneParams {
            growth_speed: f32::NAN,
            ..SceneParams::default()
        };
        assert_eq!(growth_coverage(2.5, &bad), mid);
    }

    #[test]
    fn top_corners_stay_black() {
        for &(w, h) in &[(160u32, 80u32), (280, 130), (320, 160)] {
            for preset in Preset::ALL {
                let mut p = preset.params();
                p.width = w;
                p.height = h;
                for &t in &[0.3f32, 8.0] {
                    let f = render(t, 4242, &p);
                    let m = (w.min(h) / 8).max(2);
                    for y in 0..m {
                        for x in 0..m {
                            for &(xx, yy) in &[(x, y), (w - 1 - x, y)] {
                                let c = f.pixel(xx, yy);
                                assert!(
                                    c.luma() < 24,
                                    "top corner pixel {c:?} luma {} at {xx},{yy}",
                                    c.luma()
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moons_sit_where_expected_and_scale() {
        let mut p = params_wh(320, 160);
        let f = render(8.0, 1, &p);
        // Red-dominant pixel count in the big moon area.
        let mut big = 0;
        for y in 0..80 {
            for x in 0..320 {
                let c = f.pixel(x, y);
                if c.r > 150 && c.g < 90 && c.r as i32 - c.g as i32 > 110 {
                    big += 1;
                }
            }
        }
        assert!(big > 150, "big moon red pixels: {big}");
        // Top 12.5% of frame has essentially no bright green.
        let mut green_top = 0;
        for y in 0..20 {
            for x in 0..320 {
                green_top = green_top.max(f.pixel(x, y).g);
            }
        }
        assert!(green_top < 50, "leak of green into top band: {green_top}");

        // Bigger moon_size => more red; higher moon_glow => more red halo.
        let red_total = |f: &Frame| -> u64 { f.pixels().iter().map(|c| c.r as u64).sum() };
        let small = SceneParams {
            moon_size: 0.5,
            ..p.clone()
        };
        let large = SceneParams {
            moon_size: 2.0,
            ..p.clone()
        };
        let r_small = red_total(&render(8.0, 1, &small));
        let r_mid = red_total(&f);
        let r_large = red_total(&render(8.0, 1, &large));
        assert!(
            r_small < r_mid && r_mid < r_large,
            "moon_size red sum: {r_small} {r_mid} {r_large}"
        );

        let g0 = SceneParams {
            moon_glow: 0.0,
            ..p.clone()
        };
        let g2 = SceneParams {
            moon_glow: RANGE_MOON_GLOW.1,
            ..p.clone()
        };
        let r0 = red_total(&render(8.0, 1, &g0));
        let rg2 = red_total(&render(8.0, 1, &g2));
        assert!(
            r0 < r_mid && r_mid < rg2,
            "moon_glow red sum: {r0} {r_mid} {rg2}"
        );

        // Moon pulse keeps the halo alive over time without moving the moons.
        let a = render(8.0, 1, &p);
        let b = render(9.0, 1, &p);
        let sky_red = |f: &Frame| -> u64 {
            (0..40)
                .flat_map(|y| (40..140).map(move |x| (x, y)))
                .map(|(x, y)| f.pixel(x, y).r as u64)
                .sum()
        };
        assert_ne!(sky_red(&a), sky_red(&b));

        p.width = 160;
        p.height = 80;
        assert_eq!(render(8.0, 1, &p).width(), 160);
    }

    #[test]
    fn parameters_have_expected_direction() {
        let p = params_wh(160, 80);
        let f = render(8.0, 77, &p);
        let g = mean_rgb(&f)[1];

        // glow scales brightness.
        let p0 = SceneParams {
            glow: 0.0,
            ..p.clone()
        };
        let p2 = SceneParams {
            glow: 2.0,
            ..p.clone()
        };
        let g0 = mean_rgb(&render(8.0, 77, &p0))[1];
        let g2 = mean_rgb(&render(8.0, 77, &p2))[1];
        assert!(g0 < g && g < g2, "glow mean green: {g0} {g} {g2}");

        // density: more blades => brighter field.
        let pd = SceneParams {
            density: 0.25,
            ..p.clone()
        };
        let pd2 = SceneParams {
            density: 2.0,
            ..p.clone()
        };
        let f_lo = render(8.0, 77, &pd);
        let f_hi = render(8.0, 77, &pd2);
        assert!(mean_rgb(&f_lo)[1] < g && g < mean_rgb(&f_hi)[1]);
        assert_ne!(f_lo, f_hi);

        // grass_height: taller grass lifts green mass into the upper field.
        let ph = SceneParams {
            grass_height: RANGE_GRASS_HEIGHT.0,
            ..p.clone()
        };
        let ph2 = SceneParams {
            grass_height: RANGE_GRASS_HEIGHT.1,
            ..p.clone()
        };
        let f_short = render(8.0, 77, &ph);
        let f_tall = render(8.0, 77, &ph2);
        let band_green = |f: &Frame, rows: std::ops::Range<u32>| -> u64 {
            rows.map(|yy| (0..160).map(|x| f.pixel(x, yy).g as u64).sum::<u64>())
                .sum()
        };
        assert!(band_green(&f_tall, 42..50) > band_green(&f_short, 42..50));
        // Tall grass must still stay below the moons.
        for y in 0..38 {
            for x in 0..160 {
                let c = f_tall.pixel(x, y);
                assert!(c.g < 60, "tall grass reached y={y}: {c:?}");
            }
        }

        // bloom adds soft light but never lifts pure black.
        let pb = SceneParams {
            bloom: 0.0,
            ..p.clone()
        };
        let pb2 = SceneParams {
            bloom: 2.5,
            ..p.clone()
        };
        let fb0 = render(8.0, 77, &pb);
        let fb2 = render(8.0, 77, &pb2);
        assert!(mean_rgb(&fb2)[1] > mean_rgb(&fb0)[1]);
        assert_eq!(fb0.pixel(0, 0), Rgb::BLACK);
        assert_eq!(fb2.pixel(0, 0), Rgb::BLACK);

        // light_pool = 0 removes the travelling band contrast.
        let pl = SceneParams {
            light_pool: 0.0,
            ..p.clone()
        };
        let fl = render(8.0, 77, &pl);
        assert_ne!(fl, f);
        let row_contrast = |f: &Frame, y: u32| -> f64 {
            let vals: Vec<f64> = (0..160).map(|x| f.pixel(x, y).g as f64).collect();
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / vals.len() as f64;
            var.sqrt()
        };
        let c_pool = row_contrast(&f, 68);
        let c_flat = row_contrast(&fl, 68);
        assert!(
            c_pool > c_flat,
            "pool contrast {c_pool} should exceed flat {c_flat}"
        );
    }

    #[test]
    fn growth_stages_differ_and_progress() {
        // Turn the travelling light pool off so the comparison isolates
        // growth from the 1.9 s pool wave.
        let p = SceneParams {
            light_pool: 0.0,
            ..params_wh(160, 80)
        };
        let f0 = render(0.0, 3, &p);
        let f1 = render(1.5, 3, &p);
        let f2 = render(3.0, 3, &p);
        let f3 = render(8.0, 3, &p);
        let g0 = mean_rgb(&f0)[1];
        let g1 = mean_rgb(&f1)[1];
        let g2 = mean_rgb(&f2)[1];
        let g3 = mean_rgb(&f3)[1];
        assert!(
            g0 < g1 && g1 < g2 && g2 < g3,
            "growth brightness: {g0} {g1} {g2} {g3}"
        );
        assert!(
            g0 < 14.0,
            "t=0 field should be nearly dark, got mean green {g0}"
        );
        // Mature frame has hot specks / bright blades.
        let max_g = f3.pixels().iter().map(|c| c.g).max().unwrap_or(0);
        assert!(
            max_g >= 170,
            "mature meadow should have bright glints, max green {max_g}"
        );
        // t=0 has no saturated sparks.
        let max_g0 = f0.pixels().iter().map(|c| c.g).max().unwrap_or(0);
        assert!(
            max_g0 < 160,
            "t=0 should not have mature sparks, got {max_g0}"
        );
        // The sky band stays dark across growth.
        for f in [&f0, &f1, &f2, &f3] {
            for y in 0..30 {
                for x in 0..160 {
                    assert!(f.pixel(x, y).g < 40);
                }
            }
        }
        // Growth wave: at t=1.5 more pixels have visibly brightened on the
        // left (early) half of the field than on the right (late) half.
        let brightened = |f: &Frame, f0: &Frame, x0: u32, x1: u32| -> u32 {
            let mut n = 0;
            for y in 54..80 {
                for x in x0..x1 {
                    if f.pixel(x, y).g as i32 - f0.pixel(x, y).g as i32 > 12 {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!(
            brightened(&f1, &f0, 0, 80) > brightened(&f1, &f0, 80, 160),
            "growth wave should start on the left"
        );
    }

    #[test]
    fn wind_parameters_have_effect() {
        let mk = |t: f32, tweak: fn(&mut SceneParams)| {
            let mut p = params_wh(120, 60);
            tweak(&mut p);
            render(t, 21, &p)
        };
        let diff = |a: &Frame, b: &Frame| -> u64 {
            a.pixels()
                .iter()
                .zip(b.pixels())
                .map(|(x, y)| {
                    (x.r as i64 - y.r as i64).unsigned_abs()
                        + (x.g as i64 - y.g as i64).unsigned_abs()
                        + (x.b as i64 - y.b as i64).unsigned_abs()
                })
                .sum()
        };
        let still_a = mk(8.0, |p| p.wind_sway = 0.0);
        let still_b = mk(8.3, |p| p.wind_sway = 0.0);
        let normal_a = mk(8.0, |_| {});
        let normal_b = mk(8.3, |_| {});
        let sway_b = mk(8.3, |p| p.wind_sway = 2.5);
        assert!(
            still_a != still_b,
            "ambient light pool still moves at sway 0"
        );
        assert_ne!(normal_a, normal_b);
        assert!(diff(&normal_a, &normal_b) > 0);
        assert!(diff(&normal_b, &sway_b) > 0);
        // Bias flips the prevailing lean visibly.
        let left = mk(8.0, |p| p.wind_bias = -1.0);
        let right = mk(8.0, |p| p.wind_bias = 1.0);
        assert!(diff(&left, &right) > 0);
        // wind_speed = 0 freezes the gusts in place (only the pool/star pulse moves).
        let slow_a = mk(8.0, |p| p.wind_speed = 0.0);
        let slow_b = mk(8.2, |p| p.wind_speed = 0.0);
        assert!(diff(&slow_a, &slow_b) < diff(&normal_a, &normal_b));
    }

    #[test]
    fn presets_are_distinct_at_maturity() {
        let mut frames = Vec::new();
        for preset in Preset::ALL {
            let mut p = preset.params();
            p.width = 160;
            p.height = 80;
            let f = render(8.0, 11, &p);
            let red = f.pixels().iter().filter(|c| c.r > 150 && c.g < 90).count();
            assert!(
                red > 20,
                "preset {} lost its moons ({red} red px)",
                preset.name()
            );
            let m = mean_rgb(&f);
            assert!(
                m[1] > 15.0,
                "preset {} field too dark: {m:?}",
                preset.name()
            );
            frames.push(f);
        }
        for i in 0..frames.len() {
            for j in i + 1..frames.len() {
                assert_ne!(frames[i], frames[j], "presets {i} and {j} identical");
            }
        }
    }

    // ---- Developer utilities (ignored by default) --------------------------

    fn write_png(path: &str, frame: &Frame) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let w = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(w, frame.width(), frame.height());
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        let data: Vec<u8> = frame.pixels().iter().flat_map(|p| p.to_array()).collect();
        writer.write_image_data(&data)?;
        Ok(())
    }

    fn write_png_upscaled(path: &str, frame: &Frame, scale: u32) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let w = std::io::BufWriter::new(file);
        let (fw, fh) = (frame.width(), frame.height());
        let mut enc = png::Encoder::new(w, fw * scale, fh * scale);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        let mut data = Vec::with_capacity((fw * scale * fh * scale * 3) as usize);
        for y in 0..fh {
            for _ in 0..scale {
                for x in 0..fw {
                    let c = frame.pixel(x, y).to_array();
                    for _ in 0..scale {
                        data.extend_from_slice(&c);
                    }
                }
            }
        }
        writer.write_image_data(&data)?;
        Ok(())
    }

    type Variant = (&'static str, fn(&mut SceneParams));

    /// Render preview PNGs into `/tmp/opencode/scene_preview/`.
    #[test]
    #[ignore = "developer preview: writes PNGs to /tmp/opencode/scene_preview"]
    fn preview_pngs() {
        let dir = "/tmp/opencode/scene_preview";
        let _ = std::fs::create_dir_all(dir);
        let p = params_wh(160, 80);
        for &t in &[0.0f32, 0.3, 1.5, 3.0, 8.0, 8.55] {
            let f = render(t, 2024, &p);
            let name = format!("default_160x80_t{t:.2}");
            let _ = write_png(&format!("{dir}/{name}.png"), &f);
            let _ = write_png_upscaled(&format!("{dir}/{name}_x4.png"), &f, 4);
        }
        let q = params_wh(280, 130);
        for &t in &[0.3f32, 1.5, 3.0, 8.0] {
            let f = render(t, 2024, &q);
            let _ = write_png(&format!("{dir}/default_280x130_t{t:.2}.png"), &f);
            let _ = write_png_upscaled(&format!("{dir}/default_280x130_t{t:.2}_x3.png"), &f, 3);
        }
        for preset in Preset::ALL {
            let mut pp = preset.params();
            pp.width = 160;
            pp.height = 80;
            let f = render(8.0, 2024, &pp);
            let _ = write_png_upscaled(
                &format!("{dir}/preset_{}_t8.00_x4.png", preset.name()),
                &f,
                4,
            );
        }
        let variants: [Variant; 16] = [
            ("density_lo", |p| p.density = 0.25),
            ("density_hi", |p| p.density = 2.0),
            ("glow_0", |p| p.glow = 0.0),
            ("glow_2", |p| p.glow = 2.0),
            ("bloom_0", |p| p.bloom = 0.0),
            ("bloom_2", |p| p.bloom = 2.5),
            ("pool_0", |p| p.light_pool = 0.0),
            ("pool_2", |p| p.light_pool = 2.0),
            ("sway_0", |p| p.wind_sway = 0.0),
            ("sway_2", |p| p.wind_sway = 2.5),
            ("bias_neg", |p| p.wind_bias = -1.0),
            ("grass_hi", |p| p.grass_height = 2.0),
            ("grass_lo", |p| p.grass_height = 0.4),
            ("moonsize_2", |p| p.moon_size = 2.0),
            ("moonglow_0", |p| p.moon_glow = 0.0),
            ("moonglow_2", |p| p.moon_glow = 2.5),
        ];
        for (name, tweak) in variants {
            let mut vp = p.clone();
            tweak(&mut vp);
            let f = render(8.0, 2024, &vp);
            let _ = write_png_upscaled(&format!("{dir}/variant_{name}_x4.png"), &f, 4);
        }
        // One 1.9 s light-pool period and a growth time-lapse.
        for i in 0..10 {
            let t = 8.0 + i as f32 * 0.19;
            let f = render(t, 2024, &p);
            let _ = write_png(&format!("{dir}/poolseq_{i:02}_t{t:.2}.png"), &f);
        }
        for i in 0..=8 {
            let t = i as f32 * 0.75;
            let f = render(t, 2024, &p);
            let _ = write_png_upscaled(&format!("{dir}/growseq_{i:02}_t{t:.2}_x3.png"), &f, 3);
        }
        // Tiny and odd frame sizes for sanity checks.
        for &(w, h, sc) in &[(16u32, 9u32, 24u32), (33, 17, 12)] {
            let tp = params_wh(w, h);
            let f = render(8.0, 2024, &tp);
            let _ = write_png_upscaled(&format!("{dir}/tiny_{w}x{h}_x{sc}.png"), &f, sc);
        }
        // Review frames at default 160x45 terminal cells (160x90 px), seed 1337.
        let rp = params_wh(160, 90);
        for &t in &[0.0f32, 0.5, 2.0, 4.0, 8.0, 8.7] {
            let f = render(t, 1337, &rp);
            let _ = write_png(&format!("{dir}/review_160x90_t{t:.1}.png"), &f);
            let _ = write_png_upscaled(&format!("{dir}/review_160x90_t{t:.1}_x4.png"), &f, 4);
        }
        // Aspect-ratio composition checks (moons keep the reference pairing).
        for &(w, h, sc, t) in &[
            (160u32, 80u32, 4u32, 8.0f32),
            (280u32, 130u32, 3u32, 8.0f32),
            (92u32, 92u32, 6u32, 8.0f32),
            (140u32, 140u32, 4u32, 8.0f32),
            (80u32, 140u32, 5u32, 8.0f32),
            (200u32, 64u32, 4u32, 8.0f32),
            (64u32, 160u32, 5u32, 8.0f32),
        ] {
            let ap = params_wh(w, h);
            let f = render(t, 1337, &ap);
            let _ = write_png(&format!("{dir}/aspect_{w}x{h}_t{t:.1}.png"), &f);
            let _ = write_png_upscaled(&format!("{dir}/aspect_{w}x{h}_t{t:.1}_x{sc}.png"), &f, sc);
        }
        // Larger "screenshot" viewport ~220x185 px and 280x130 at growth stages.
        let big = params_wh(220, 185);
        for &t in &[0.5f32, 2.0, 4.0, 8.0, 8.7] {
            let f = render(t, 1337, &big);
            let _ = write_png(&format!("{dir}/review_220x185_t{t:.1}.png"), &f);
            let _ = write_png_upscaled(&format!("{dir}/review_220x185_t{t:.1}_x3.png"), &f, 3);
        }
        let mid = params_wh(280, 130);
        for &t in &[0.5f32, 2.0, 8.0] {
            let f = render(t, 1337, &mid);
            let _ = write_png(&format!("{dir}/review_280x130_t{t:.1}.png"), &f);
        }
        // Wind time-strip: six frames across 1.5 s showing travelling swaths.
        for i in 0..6 {
            let t = 8.0 + i as f32 * 0.25;
            let f = render(t, 1337, &p);
            let _ = write_png(&format!("{dir}/wind_160x90_{i}.png"), &f);
            let f = render(t, 1337, &params_wh(220, 185));
            let _ = write_png(&format!("{dir}/wind_220x185_{i}.png"), &f);
        }
        // Presets and slower/faster wind at the default terminal viewport.
        for preset in Preset::ALL {
            let mut pp = preset.params();
            pp.width = 160;
            pp.height = 90;
            for &t in &[2.0f32, 8.0] {
                let f = render(t, 1337, &pp);
                let _ = write_png_upscaled(
                    &format!("{dir}/review_160x90_{}_t{t:.1}_x4.png", preset.name()),
                    &f,
                    4,
                );
            }
        }
    }

    #[test]
    #[ignore = "stage profiler: run with --release --ignored --nocapture"]
    fn profile_stages() {
        use std::hint::black_box;
        use std::time::Instant;
        for &(w, h, s) in &[(160u32, 80u32, 2usize), (220, 185, 2), (320, 160, 2)] {
            let p = params_wh(w, h);
            let (t, seed) = (8.0f32, 1337u64);
            let iw = w as usize * s;
            let ih = h as usize * s;
            for _ in 0..3 {
                black_box(render(t, seed, &p));
            }
            let n = 20;
            let mut mn = [f64::INFINITY; 6];
            let mut sum = [0.0f64; 6];
            // Full render for the same frame, for comparison.
            let (mut r_min, mut r_sum) = (f64::INFINITY, 0.0f64);
            for _ in 0..n {
                let t0 = std::time::Instant::now();
                black_box(render(t, seed, &p));
                let dt = t0.elapsed().as_secs_f64() * 1e3;
                r_min = r_min.min(dt);
                r_sum += dt;
            }
            println!(
                "profile {w}x{h} render-only: min {r_min:.2} ms  mean {:.2} ms",
                r_sum / n as f64
            );
            for _ in 0..n {
                let t0 = Instant::now();
                let mut hdr = vec![0.0f32; iw * ih * 3];
                grass::draw_blades(&mut hdr, iw, ih, t, seed, &p);
                let t1 = Instant::now();
                let mut lin = post::resolve(&hdr, w as usize, h as usize, s);
                let t2 = Instant::now();
                moon::draw_stars(&mut lin, w as usize, h as usize, t, seed);
                grass::draw_canopy(&mut lin, w as usize, h as usize, t, seed, &p);
                let t3 = Instant::now();
                post::add_bloom(&mut lin, w as usize, h as usize, p.bloom);
                let t4 = Instant::now();
                moon::add_moons(&mut lin, w as usize, h as usize, t, &p);
                let t5 = Instant::now();
                let f = post::tonemap_to_frame(&lin, w, h, seed);
                let t6 = Instant::now();
                black_box(&f);
                let d = [
                    t1.duration_since(t0).as_secs_f64() * 1e3,
                    t2.duration_since(t1).as_secs_f64() * 1e3,
                    t3.duration_since(t2).as_secs_f64() * 1e3,
                    t4.duration_since(t3).as_secs_f64() * 1e3,
                    t5.duration_since(t4).as_secs_f64() * 1e3,
                    t6.duration_since(t5).as_secs_f64() * 1e3,
                ];
                for i in 0..6 {
                    mn[i] = mn[i].min(d[i]);
                    sum[i] += d[i];
                }
            }
            let f = |v: &[f64; 6]| {
                [
                    v[0] / n as f64,
                    v[1] / n as f64,
                    v[2] / n as f64,
                    v[3] / n as f64,
                    v[4] / n as f64,
                    v[5] / n as f64,
                ]
            };
            let a = f(&sum);
            println!(
                "profile {w}x{h} min:  blades {:.2}  resolve {:.2}  canopy {:.2}  bloom {:.2}  moons {:.2}  tonemap {:.2}  sum {:.2} ms",
                mn[0],
                mn[1],
                mn[2],
                mn[3],
                mn[4],
                mn[5],
                mn.iter().sum::<f64>()
            );
            println!(
                "profile {w}x{h} mean: blades {:.2}  resolve {:.2}  canopy {:.2}  bloom {:.2}  moons {:.2}  tonemap {:.2}  sum {:.2} ms",
                a[0],
                a[1],
                a[2],
                a[3],
                a[4],
                a[5],
                a.iter().sum::<f64>()
            );
        }
    }

    /// Measure mature (t ~ 8 s) render time; run in release with
    /// `cargo test --release --lib scene:: -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark: run with --ignored --nocapture"]
    fn bench_frame_times() {
        use std::time::Instant;
        // 60 fps targets (release, single thread) with a dev-profile allowance.
        let dev_allowance = if cfg!(debug_assertions) { 1.40 } else { 1.0 };
        for &(w, h, iters, budget) in &[
            (160u32, 80u32, 60u32, 6.0f64),
            (160u32, 90u32, 50u32, 6.0f64),
            (220u32, 185u32, 36u32, 12.0f64),
            (240u32, 120u32, 40u32, 12.0f64),
            (280u32, 130u32, 36u32, 14.0f64),
            (320u32, 160u32, 28u32, 16.0f64),
        ] {
            let budget = budget * dev_allowance;
            let p = params_wh(w, h);
            for i in 0..5 {
                std::hint::black_box(render(8.0 + i as f32 * 0.05, 99, &p));
            }
            let mut best = f64::INFINITY;
            let mut total = 0.0;
            let mut samples = Vec::with_capacity(iters as usize);
            for i in 0..iters {
                let t = 8.0 + (i % 7) as f32 * 0.137;
                let t0 = Instant::now();
                let f = render(t, 1234, &p);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(&f);
                total += dt;
                best = best.min(dt);
                samples.push(dt);
            }
            samples.sort_by(f64::total_cmp);
            let avg = total / iters as f64;
            let median = samples[samples.len() / 2];
            println!(
                "scene bench {w}x{h} (mature): avg {avg:.2} ms  median {median:.2} ms  best {best:.2} ms  (budget {budget:.1} ms)"
            );
            assert!(
                median <= budget,
                "{w}x{h}: median {median:.2} ms exceeds 60 fps budget {budget:.2} ms (avg {avg:.2})"
            );
        }
    }
}
