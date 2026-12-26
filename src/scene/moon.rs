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

/// (bbox centre x / width, bbox centre y / height, outer radius / height).
const BIG_MOON: (f32, f32, f32) = (0.507, 0.205, 0.098);
const SMALL_MOON: (f32, f32, f32) = (0.591, 0.133, 0.066);

/// Halo reach around the silhouette, in units of R.
const HALO_REACH: f32 = 2.3;
/// Halo falloff scales (in R) for the tight and wide glow terms.
const HALO_SIGMA_TIGHT: f32 = 0.11;
const HALO_SIGMA_WIDE: f32 = 0.55;
const HALO_AMP_TIGHT: f32 = 0.045;
const HALO_AMP_WIDE: f32 = 0.012;
/// The halo is weaker inside the concave bay than around the outer limb.
const BAY_FACTOR: f32 = 0.45;

/// Add a sparse handful of extremely faint stars to the internal sky buffer.
pub(crate) fn draw_stars(hdr: &mut [f32], iw: usize, ih: usize, t: f32, seed: u64) {
    let f40 = time_phase(t, 40.0);
    let iw_f = iw as f32;
    let ih_f = ih as f32;
    let mut rng = Rng::new(mix64(seed ^ STAR_SALT));
    let n = 26;
    let sigma = (0.0013 * ih_f).max(0.62);
    let rad = 3.0 * sigma;
    let inv = 1.0 / (2.0 * sigma * sigma);
    for _ in 0..n {
        let x = rng.range(0.07, 0.93) * iw_f;
        let y = rng.range(0.045, 0.575) * ih_f;
        let base = rng.range(0.0014, 0.0068);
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

    let big = Crescent {
        bbox_cx: BIG_MOON.0 * wf,
        cy: BIG_MOON.1 * hf,
        r: BIG_MOON.2 * hf * p.moon_size,
        halo_gain: p.moon_glow * pulse_big,
        pulse: pulse_big,
    };
    let small = Crescent {
        bbox_cx: SMALL_MOON.0 * wf,
        cy: SMALL_MOON.1 * hf,
        r: SMALL_MOON.2 * hf * p.moon_size,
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
            // Inside the concave bay the halo is softer than around the limb.
            let bay = if d_out < 0.0 && d_cut < 0.0 {
                BAY_FACTOR
            } else {
                1.0
            };

            if sdf >= 1.0 {
                if halo_on {
                    let dn = sdf * inv_r;
                    if dn < HALO_REACH {
                        let fade = smoothstep(HALO_REACH, HALO_REACH - 1.0, dn);
                        let halo = halo_profile(dn) * bay * fade * c.halo_gain;
                        lin[idx] += halo;
                        lin[idx + 1] += halo * 0.010;
                        lin[idx + 2] += halo * 0.014;
                    }
                }
                continue;
            }

            // The halo also glows slightly under the body.
            if halo_on {
                let dn = sdf.max(0.0) * inv_r;
                let halo = halo_profile(dn) * bay * c.halo_gain;
                lin[idx] += halo;
                lin[idx + 1] += halo * 0.010;
                lin[idx + 2] += halo * 0.014;
            }

            // Anti-aliased body.
            let cov = clamp(0.5 - sdf, 0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let u_out = (-d_out).max(0.0);
            let u_cut = d_cut.max(0.0);
            let m = u_cut / (u_out + u_cut + 1e-6);
            let shade = smoothstep(0.08, 0.92, m);
            let body_r = (2.2 + 2.4 * shade) * (0.97 + 0.03 * c.pulse);
            let body_g = 0.0050 + 0.0038 * shade;
            let body_b = 0.0065 + 0.0020 * shade;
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

    #[test]
    fn moon_lights_only_near_its_centres() {
        let p = SceneParams::default();
        let (w, h) = (160u32, 80u32);
        let mut lin = vec![0.0f32; (w * h * 3) as usize];
        add_moons(&mut lin, w as usize, h as usize, 2.5, &p);
        let frame = post::tonemap_to_frame(&lin, w, h, 7);
        // The big moon bbox centre is around (0.507W, 0.205H).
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
        // Top corners stay black.
        for &(x, y) in &[(0, 0), (w - 1, 0), (2, 2), (w - 3, 2)] {
            let c = frame.pixel(x, y);
            assert!(c.luma() < 24, "corner not black: {c:?}");
        }
        // Halo present with moon_glow > 0, absent when 0.
        let mut p0 = p.clone();
        p0.moon_glow = 0.0;
        let mut lin0 = vec![0.0f32; (w * h * 3) as usize];
        add_moons(&mut lin0, w as usize, h as usize, 2.5, &p0);
        let f0 = post::tonemap_to_frame(&lin0, w, h, 7);
        // A point just outside the outer limb at mid-height of the big moon.
        let px = ((0.507 * w as f32) + 7.0) as u32;
        assert!(frame.pixel(px, by).r > f0.pixel(px, by).r + 10);
        // The quiet top-left sky is black in both.
        assert_eq!(frame.pixel(4, 4), crate::frame::Rgb::BLACK);
        assert_eq!(f0.pixel(4, 4), crate::frame::Rgb::BLACK);
    }
}
