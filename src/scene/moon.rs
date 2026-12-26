//! Night sky: faint stars and the twin red crescent moons.
//!
//! The moons are drawn after bloom/at output resolution with analytic signed
//! distance anti-aliasing, so `moon_glow == 0` yields crisp discs with no
//! accidental post-bloom aura. The halo itself is an explicit additive glow
//! hugging the crescent silhouette, scaled by `moon_glow` and a gentle pulse.

use super::noise::{clamp, smoothstep, time_phase};
use super::rng::{Rng, mix64};
use crate::params::SceneParams;

const TAU: f32 = std::f32::consts::TAU;
const STAR_SALT: u64 = 0x3D9A_77C1_0B6E_52F3;

/// Crescent geometry, in units of the outer radius `R`.
///
/// The cut-out disc has radius `CUT_R * R` and is shifted `CUT_SHIFT * R` to
/// the left of the outer disc; this yields horns at x ≈ +0.0725 R, y ≈ ±0.997 R
/// and a mid-height thickness of ≈ 0.345 R, matching the reference frames.
const CUT_SHIFT: f32 = 0.50;
const CUT_R: f32 = 1.155;
/// Offset of the crescent's bounding-box centre from the outer-disc centre.
const BBOX_OFF: f32 = 0.536_25;
/// Half-width of the crescent's bounding box, in units of the outer radius.
const BBOX_HALF: f32 = 0.463_75;

/// The pair is anchored to the horizontal centre of the frame and laid out in
/// height units so that the reference composition survives any aspect ratio:
/// big bbox centre at `centre + 0.010·H`, small at `centre + 0.126·H` (at the
/// reference aspect 1000:720 these equal 0.507·W and 0.591·W).
/// y positions and outer radii are height-relative (y / height, R / height).
const BIG_BBOX_X_H: f32 = 0.010;
const SMALL_BBOX_X_H: f32 = 0.126;
const BIG_MOON: (f32, f32) = (0.205, 0.098);
const SMALL_MOON: (f32, f32) = (0.133, 0.066);

/// Glow reach around the silhouette, in units of R. Deliberately tiny: just a
/// tight rim of dark red hugging the crescent edge, never a disc or ring.
const HALO_REACH: f32 = 0.42;
/// Falloff scales (in R) for the tight rim and the faint outer breath.
const HALO_SIGMA_TIGHT: f32 = 0.045;
const HALO_SIGMA_WIDE: f32 = 0.17;
const HALO_AMP_TIGHT: f32 = 0.030;
const HALO_AMP_WIDE: f32 = 0.0030;

/// Add a sparse handful of extremely faint stars to the internal sky buffer.
pub(crate) fn draw_stars(hdr: &mut [f32], iw: usize, ih: usize, t: f32, seed: u64) {
    let f40 = time_phase(t, 40.0);
    let iw_f = iw as f32;
    let ih_f = ih as f32;
    let mut rng = Rng::new(mix64(seed ^ STAR_SALT));
    let n = 18;
    let sigma = (0.0013 * ih_f).max(0.62);
    let rad = 3.0 * sigma;
    let inv = 1.0 / (2.0 * sigma * sigma);
    for _ in 0..n {
        let x = rng.range(0.07, 0.93) * iw_f;
        let y = rng.range(0.045, 0.575) * ih_f;
        let base = rng.range(0.0010, 0.0050);
        let k = 2.0 + (rng.next_f32() * 7.0).floor();
        let ph = rng.next_f32();
        let tw = 0.72 + 0.28 * (TAU * (k * f40 + ph)).sin();
        let b = base * tw;
        let col = [b * 0.82, b * 0.95, b * 1.02];

        let x_lo = ((x - rad - 0.5).floor() as i32).max(0);
        let x_hi = ((x + rad - 0.5).ceil() as i32).min(iw as i32 - 1);
        let y_lo = ((y - rad - 0.5).floor() as i32).max(0);
        let y_hi = ((y + rad - 0.5).ceil() as i32).min(ih as i32 - 1);
        if x_lo > x_hi || y_lo > y_hi {
            continue;
        }
        for yi in y_lo..=y_hi {
            let dy = yi as f32 + 0.5 - y;
            let row = yi as usize * iw;
            for xi in x_lo..=x_hi {
                let dx = xi as f32 + 0.5 - x;
                let w = (-(dx * dx + dy * dy) * inv).exp();
                let idx = (row + xi as usize) * 3;
                hdr[idx] += col[0] * w;
                hdr[idx + 1] += col[1] * w;
                hdr[idx + 2] += col[2] * w;
            }
        }
    }
}

/// One crescent moon to draw, in output-pixel coordinates.
struct Crescent {
    bbox_cx: f32,
    cy: f32,
    r: f32,
    halo_gain: f32,
    pulse: f32,
}

/// Add both moons (bodies + halos) to the bloomed linear output buffer.
pub(crate) fn add_moons(lin: &mut [f32], w: usize, h: usize, t: f32, p: &SceneParams) {
    if w == 0 || h == 0 || !p.moon_size.is_finite() || p.moon_size <= 0.0 {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    let f40 = time_phase(t, 40.0);
    let pulse_big = 1.0 + 0.060 * (TAU * (9.0 * f40 + 0.13)).sin();
    let pulse_small = 1.0 + 0.065 * (TAU * (11.0 * f40 + 0.61)).sin();
    let r_big = BIG_MOON.1 * hf * p.moon_size;
    let r_small = SMALL_MOON.1 * hf * p.moon_size;

    // Anchor the pair horizontally around the frame centre, keeping both
    // crescents inside the frame with a small margin when the aspect ratio is
    // extreme (clamped to the pair's own centre if it is wider than the frame).
    let left_rel = BIG_BBOX_X_H * hf - BBOX_HALF * r_big;
    let right_rel = SMALL_BBOX_X_H * hf + BBOX_HALF * r_small;
    let margin = 0.02 * wf.min(hf);
    let lo = margin - left_rel;
    let hi = wf - margin - right_rel;
    let anchor_x = if lo <= hi {
        (wf * 0.5).clamp(lo, hi)
    } else {
        0.5 * (lo + hi)
    };

    let big = Crescent {
        bbox_cx: anchor_x + BIG_BBOX_X_H * hf,
        cy: BIG_MOON.0 * hf,
        r: r_big,
        halo_gain: p.moon_glow * pulse_big,
        pulse: pulse_big,
    };
    let small = Crescent {
        bbox_cx: anchor_x + SMALL_BBOX_X_H * hf,
        cy: SMALL_MOON.0 * hf,
        r: r_small,
        halo_gain: p.moon_glow * pulse_small,
        pulse: pulse_small,
    };
    add_crescent(lin, w, h, &big);
    add_crescent(lin, w, h, &small);
}

#[inline]
fn halo_profile(dn: f32) -> f32 {
    HALO_AMP_TIGHT * (-dn / HALO_SIGMA_TIGHT).exp() + HALO_AMP_WIDE * (-dn / HALO_SIGMA_WIDE).exp()
}

fn add_crescent(lin: &mut [f32], w: usize, h: usize, c: &Crescent) {
    let r = c.r;
    if !r.is_finite() || r <= 1e-4 {
        return;
    }
    let cx = c.bbox_cx - BBOX_OFF * r;
    let cy = c.cy;
    let cut_x = cx - CUT_SHIFT * r;
    let cut_r = CUT_R * r;

    // Bounding box of the halo region.
    let pad_l = (CUT_SHIFT + CUT_R + HALO_REACH) * r;
    let pad_r = (1.0 + HALO_REACH) * r;
    let pad_y = (0.997_4 + HALO_REACH) * r;
    let x_lo = ((cx - pad_l - 0.5).floor() as i32).max(0);
    let x_hi = ((cx + pad_r - 0.5).ceil() as i32).min(w as i32 - 1);
    let y_lo = ((cy - pad_y - 0.5).floor() as i32).max(0);
    let y_hi = ((cy + pad_y - 0.5).ceil() as i32).min(h as i32 - 1);
    if x_lo > x_hi || y_lo > y_hi {
        return;
    }

    let inv_r = 1.0 / r;
    let halo_on = c.halo_gain > 0.0;

    for yi in y_lo..=y_hi {
        let dy = yi as f32 + 0.5 - cy;
        let row = yi as usize * w;
        for xi in x_lo..=x_hi {
            let px = xi as f32 + 0.5;
            let dxo = px - cx;
            let d_out = (dxo * dxo + dy * dy).sqrt() - r;
            let dxc = px - cut_x;
            let d_cut = (dxc * dxc + dy * dy).sqrt() - cut_r;
            let sdf = d_out.max(-d_cut);

            let idx = (row + xi as usize) * 3;

            if sdf >= 1.0 {
                if halo_on {
                    let dn = sdf * inv_r;
                    if dn < HALO_REACH {
                        let fade = smoothstep(HALO_REACH, HALO_REACH * 0.45, dn);
                        let halo = halo_profile(dn) * fade * c.halo_gain;
                        lin[idx] += halo;
                        lin[idx + 1] += halo * 0.010;
                        lin[idx + 2] += halo * 0.014;
                    }
                }
                continue;
            }

            // The rim glow also sits a hair under the body edge.
            if halo_on {
                let dn = sdf.max(0.0) * inv_r;
                let halo = halo_profile(dn) * c.halo_gain;
                lin[idx] += halo;
                lin[idx + 1] += halo * 0.010;
                lin[idx + 2] += halo * 0.014;
            }

            // Anti-aliased, flat-ish saturated red body with a subtle deeper
            // inner edge and brighter outer limb.
            let cov = clamp(0.5 - sdf, 0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let u_out = (-d_out).max(0.0);
            let u_cut = d_cut.max(0.0);
            let m = u_cut / (u_out + u_cut + 1e-6);
            let shade = smoothstep(0.05, 0.95, m);
            let body_r = (3.5 + 1.3 * shade) * (0.985 + 0.015 * c.pulse);
            let body_g = 0.0052 + 0.0026 * shade;
            let body_b = 0.0068 + 0.0018 * shade;
            lin[idx] += cov * body_r;
            lin[idx + 1] += cov * body_g;
            lin[idx + 2] += cov * body_b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::post;

    /// Find horizontal runs of columns that contain bright body pixels.
    fn body_runs(lin: &[f32], w: usize, h: usize) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        let mut start: Option<usize> = None;
        for x in 0..w {
            let has = (0..h).any(|y| lin[(y * w + x) * 3] > 0.8);
            match (has, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    runs.push((s, x - 1));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            runs.push((s, w - 1));
        }
        runs
    }

    #[test]
    fn moon_lights_only_near_its_centres() {
        let p = SceneParams::default();
        let (w, h) = (160u32, 80u32);
        let mut lin = vec![0.0f32; (w * h * 3) as usize];
        add_moons(&mut lin, w as usize, h as usize, 2.5, &p);
        let frame = post::tonemap_to_frame(&lin, w, h, 7);
        let bx = (0.507 * w as f32) as u32;
        let by = (0.205 * h as f32) as u32;
        let mut red = 0;
        for y in by.saturating_sub(10)..(by + 11).min(h) {
            for x in bx.saturating_sub(10)..(bx + 10).min(w) {
                let c = frame.pixel(x, y);
                if c.r > 200 && c.g < 60 {
                    red += 1;
                }
            }
        }
        assert!(
            red > 20,
            "expected red crescent pixels near big moon, got {red}"
        );
        // Quiet sky stays black.
        for &(x, y) in &[(0, 0), (w - 1, 0), (2, 2), (w - 3, 2), (4, 30)] {
            let c = frame.pixel(x, y);
            assert!(c.luma() < 24, "sky pixel not dark: {c:?}");
        }
        // moon_glow = 0 removes the tight rim; glow > 0 adds red only right at
        // the limb. There must be no wide halo disc: well away from the
        // crescent (bay centre / far outside) both are black either way.
        let p0 = SceneParams {
            moon_glow: 0.0,
            ..p.clone()
        };
        let mut lin0 = vec![0.0f32; (w * h * 3) as usize];
        add_moons(&mut lin0, w as usize, h as usize, 2.5, &p0);
        let r = 0.098 * h as f32;
        let cx = 0.507 * w as f32 - BBOX_OFF * r;
        let cy = 0.205 * h as f32;
        // One pixel outside the outer limb at mid-height.
        let xi = ((cx + r + 1.0) as usize).min(w as usize - 1);
        let yi = cy as usize;
        let glow_px = lin[(yi * w as usize + xi) * 3];
        let plain_px = lin0[(yi * w as usize + xi) * 3];
        assert!(
            glow_px > plain_px + 0.002,
            "moon_glow should add a rim: {glow_px} vs {plain_px}"
        );
        // Inside the concave bay centre, no red disc appears.
        let bay_x = (cx - CUT_SHIFT * r) as usize;
        assert!(lin[(yi * w as usize + bay_x) * 3] < 0.002);
        // Far outside the limb: black in both.
        let far_x = (cx + r + 9.0) as usize;
        assert!(lin[(yi * w as usize + far_x) * 3] < 0.0005);
        assert!(lin0[(yi * w as usize + far_x) * 3] < 0.0005);
        // Top corners and quiet sky remain pure black when glow = 0 too.
        let f0 = post::tonemap_to_frame(&lin0, w, h, 7);
        assert_eq!(f0.pixel(0, 0), crate::frame::Rgb::BLACK);
        assert_eq!(f0.pixel(4, 30), crate::frame::Rgb::BLACK);
    }

    #[test]
    fn crescent_layout_is_aspect_invariant_and_never_collides() {
        // (width, height) covering wide, reference, square-ish and tall frames.
        for &(w, h) in &[
            (160u32, 90u32),
            (160, 80),
            (280, 130),
            (92, 92),
            (140, 140),
            (80, 140),
            (64, 160),
            (320, 160),
            (200, 64),
        ] {
            let p = SceneParams::default();
            let mut lin = vec![0.0f32; (w * h * 3) as usize];
            add_moons(&mut lin, w as usize, h as usize, 8.0, &p);
            let runs = body_runs(&lin, w as usize, h as usize);
            assert_eq!(
                runs.len(),
                2,
                "{w}x{h}: expected two separate crescents, got {runs:?}"
            );
            let (b0, b1) = (runs[0], runs[1]);
            // Visible gap between the big (left) and small (right) crescents.
            assert!(
                b1.0 >= b0.1 + 2,
                "{w}x{h}: crescents touch or collide: {b0:?} {b1:?}"
            );
            // Bounding-box centres follow the height-anchored composition.
            let big_c = 0.5 * (b0.0 + b0.1) as f32 + 0.5;
            let small_c = 0.5 * (b1.0 + b1.1) as f32 + 0.5;
            let hf = h as f32;
            let expect_big = w as f32 * 0.5 + BIG_BBOX_X_H * hf;
            let expect_small = w as f32 * 0.5 + SMALL_BBOX_X_H * hf;
            assert!(
                (big_c - expect_big).abs() <= 1.6,
                "{w}x{h}: big centre {big_c} vs {expect_big}"
            );
            assert!(
                (small_c - expect_small).abs() <= 1.6,
                "{w}x{h}: small centre {small_c} vs {expect_small}"
            );
        }
    }
}
