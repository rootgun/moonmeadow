//! The night meadow: growth, wind, blades, plumes, glints and light pool.
//!
//! Everything is accumulated additively in linear light into the internal
//! supersampled HDR buffer. Geometry is expressed in "height units" (1 hu =
//! frame height) so that the composition is resolution independent.
//!
//! There are deliberately no round splats in the meadow: every sparkle is a
//! thin, elongated glint or a barb of a grass plume aligned with the blade.

use super::noise::{clamp, fbm2, lerp, smoothstep, time_phase, value_noise};
use super::rng::{Rng, mix64};
use crate::params::SceneParams;

const TAU: f32 = std::f32::consts::TAU;
const PI: f32 = std::f32::consts::PI;

/// Nominal seconds from planting to full maturity (scaled by `growth_speed`).
pub(crate) const GROWTH_SECONDS: f32 = 6.0;
/// Period of the wind pattern in seconds (at `wind_speed == 1`).
const WIND_PERIOD: f32 = 4.0;
/// Period of the travelling pool of light in seconds.
const POOL_PERIOD: f32 = 1.9;

// Look / density tuning constants.
const N_FRINGE_BLADES: f32 = 320.0;
const N_UNDER_BLADES: f32 = 820.0;
const N_MAIN_BLADES: f32 = 600.0;
const LMAX_HU: f32 = 0.205;
const UNDER_EMIT: f32 = 0.52;
const EMIT_BLADE: f32 = 0.085;
const GROUND_G: f32 = 0.0088;
const HAZE_G: f32 = 0.012;
const TIP_MIN_HU: f32 = 0.52;
const RIM_G: f32 = 0.006;
const PLUME_FRACTION: f32 = 0.46;
const GLINT_FRACTION: f32 = 0.30;

const BLADE_SALT: u64 = 0x51A7_3C1D_9B2E_4F05;
const HORIZON_SALT: u64 = 0x2F6E_1A8B_7C4D_3311;

/// Horizon silhouette y (in height units) at normalized x `u`.
///
/// Organic, seed-varied rolling hills: y ≈ 0.65–0.74 with a mean around 0.70.
#[inline]
pub(crate) fn horizon_at(u: f32, ph1: f32, ph2: f32) -> f32 {
    let h = 0.698 - 0.0180 * (TAU * (u + 0.03 * ph1)).cos()
        + 0.0110 * (TAU * (2.0 * u + 0.18 + 0.33 * ph1)).cos()
        + 0.0070 * (TAU * (3.0 * u + 0.42 + 0.27 * ph2)).sin()
        + 0.0045 * (TAU * (5.0 * u + 0.61 + 0.40 * ph1)).sin()
        + 0.0025 * (TAU * (8.0 * u + 0.23 + 0.57 * ph2)).sin();
    clamp(h, 0.655, 0.738)
}

/// Normalized growth time: `t <= 0` maps to 0, `1.0` is full maturity.
#[inline]
pub(crate) fn growth_time(t: f32, p: &SceneParams) -> f32 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    let tn = (t as f64) * (p.growth_speed as f64) / (GROWTH_SECONDS as f64);
    if tn >= 2.0 { 2.0 } else { tn as f32 }
}

/// Growth of one blade, in `[0, 1]`.
///
/// `tnorm` is [`growth_time`]; `xu` the normalized x root, `s` the root depth
/// (0 = far horizon, 1 = foreground); `rd`, `ru` are uniform random draws for
/// the per-blade delay and duration.
#[inline]
pub(crate) fn blade_growth(tnorm: f32, xu: f32, s: f32, rd: f32, ru: f32) -> f32 {
    if !tnorm.is_finite() || tnorm <= 0.0 {
        return 0.0;
    }
    // Delay wave sweeps from the foreground-left towards background-right.
    let w = 0.78 * xu + 0.22 * (1.0 - s);
    let delay = 0.020 + 0.300 * w + 0.070 * rd;
    let dur = 0.30 + 0.30 * ru;
    smoothstep(0.0, 1.0, (tnorm - delay) / dur)
}

/// Mean blade growth in `[0, 1]`, by fixed deterministic quadrature over the
/// same distribution `draw_grass` samples blades from.
pub(crate) fn coverage_at(tnorm: f32) -> f32 {
    if !tnorm.is_finite() || tnorm <= 0.0 {
        return 0.0;
    }
    if tnorm >= 0.95 {
        return 1.0;
    }
    const NU: usize = 8;
    const NS: usize = 4;
    const ND: usize = 4;
    const NR: usize = 4;
    let mut sum = 0.0f32;
    for iu in 0..NU {
        let xu = (iu as f32 + 0.5) / NU as f32;
        for is in 0..NS {
            let s = (is as f32 + 0.5) / NS as f32;
            for id in 0..ND {
                let rd = (id as f32 + 0.5) / ND as f32;
                for ir in 0..NR {
                    let ru = (ir as f32 + 0.5) / NR as f32;
                    sum += blade_growth(tnorm, xu, s, rd, ru);
                }
            }
        }
    }
    sum / (NU * NS * ND * NR) as f32
}

/// Travelling gust field in roughly `[-1, 1]`.
///
/// `u` = normalized x, `s` = root depth, `tw` = wind phase in `[0, 1)` (already
/// multiplied by `wind_speed`), `dir` = wind travel direction (+1 right),
/// `ph` = seed phase in `[0, 1)`.
#[inline]
fn gust(u: f32, s: f32, tw: f32, dir: f32, ph: f32) -> f32 {
    let p1 = 1.45 * u + 0.23 * s - dir * tw + 0.37 * ph;
    let p2 = 2.85 * u - 0.55 * s - 2.0 * dir * tw + 0.31 + 0.17 * ph;
    let p3 = 5.10 * u + 0.90 * s - 3.0 * dir * tw + 0.67 - 0.11 * ph;
    0.58 * (TAU * p1).sin() + 0.27 * (TAU * p2).sin() + 0.15 * (TAU * p3).sin()
}

/// Travelling pool of light. Returns `(brightness factor, band membership)`.
///
/// `pfrac` is the phase within [`POOL_PERIOD`] in `[0, 1)`. At `lp == 0` the
/// field is uniformly moonlit.
#[inline]
pub(crate) fn pool_at(xu: f32, s: f32, pfrac: f32, lp: f32) -> (f32, f32) {
    if lp <= 0.0 {
        return (1.0, 0.60);
    }
    let ph = TAU * pfrac;
    let p0 = 0.5 + 0.5 * (ph - 0.50).cos(); // 1 at the bright phase, 0 at dim
    let sw = smoothstep(0.52, 0.98, s);

    // Broad foreground band drifting across the right-centre of the field.
    let cx = 0.660 + 0.075 * (ph - 0.50).cos();
    let dx = (xu - cx) / 0.235;
    let b1 = (-dx * dx).exp();

    // Secondary ridge hugging the horizon, out of phase with the main band.
    let rcx = 0.655 + 0.075 * (ph + 1.6).cos();
    let drx = (xu - rcx) / 0.24;
    let ds = (s - 0.10) / 0.16;
    let ridge = (-drx * drx).exp() * (-ds * ds).exp();

    let b1w = b1 * (0.44 + 0.78 * p0) * (0.30 + 0.70 * sw);
    let ridgew = ridge * (0.20 + 5.10 * (1.0 - p0));
    let glow_w = 0.10 * (0.5 + 0.5 * sw);

    let x = (b1w + ridgew + glow_w * p0 + 0.05).max(0.14);
    let band = clamp(b1w * 1.25 + ridgew * 0.42, 0.0, 1.4);
    let global = 0.75 + 0.33 * p0;
    // Let the dim upper field sit lower than the luminous foreground.
    let base_w = 0.80 + 0.22 * sw;
    let factor = global * (base_w + lp * 1.60 * (x - 0.44));
    (clamp(factor, 0.12, 6.2), band)
}

/// Internal HDR target for additive splats.
struct FrameBuf<'a> {
    buf: &'a mut [f32],
    iw: usize,
    ih: usize,
}

impl FrameBuf<'_> {
    /// Additive anti-aliased line segment with along-track windowing so that
    /// chained segments of one blade meet without bright beads at the joints.
    #[inline]
    fn splat_segment(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        r: f32,
        col: [f32; 3],
        ends: (bool, bool),
    ) {
        let (first, last) = ends;
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len2 = dx * dx + dy * dy;
        if len2 < 1e-9 {
            return;
        }
        let iw = self.iw;
        let ih = self.ih;
        let len = len2.sqrt();
        let hl = 0.5 * len;
        let c = 0.60 + 0.40 * r; // half-width of the joint cross-fade zone (px)
        let pad = r + c + 0.65;

        let x_lo = ((a.0.min(b.0) - pad - 0.5).floor() as i32).max(0);
        let x_hi = ((a.0.max(b.0) + pad - 0.5).ceil() as i32).min(iw as i32 - 1);
        let y_lo = ((a.1.min(b.1) - pad - 0.5).floor() as i32).max(0);
        let y_hi = ((a.1.max(b.1) + pad - 0.5).ceil() as i32).min(ih as i32 - 1);
        if x_lo > x_hi || y_lo > y_hi {
            return;
        }

        let inv_len2 = 1.0 / len2;
        let inv_2c = 1.0 / (2.0 * c);
        let reach = r + 0.5;
        let reach2 = reach * reach;
        let cr = col[0];
        let cg = col[1];
        let cb = col[2];
        let buf = &mut *self.buf;

        for yi in y_lo..=y_hi {
            let py = yi as f32 + 0.5;
            let oy = py - a.1;
            let row = yi as usize * iw;
            for xi in x_lo..=x_hi {
                let px = xi as f32 + 0.5;
                let ox = px - a.0;
                let t_un = (ox * dx + oy * dy) * inv_len2;
                let tc = t_un.clamp(0.0, 1.0);
                let qx = ox - dx * tc;
                let qy = oy - dy * tc;
                let d2 = qx * qx + qy * qy;
                if d2 >= reach2 {
                    continue;
                }
                let d = d2.sqrt();
                let mut cov = reach - d;
                if cov > 1.0 {
                    cov = 1.0;
                }
                if cov <= 0.0 {
                    continue;
                }
                if !(first && last) {
                    let along = (t_un - 0.5) * len;
                    let mut w = 1.0;
                    if !first {
                        w *= clamp((along + hl + c) * inv_2c, 0.0, 1.0);
                    }
                    if !last {
                        w *= clamp((hl + c - along) * inv_2c, 0.0, 1.0);
                    }
                    cov *= w;
                    if cov <= 0.0 {
                        continue;
                    }
                }
                let idx = (row + xi as usize) * 3;
                buf[idx] += cr * cov;
                buf[idx + 1] += cg * cov;
                buf[idx + 2] += cb * cov;
            }
        }
    }
}

/// Point and unit tangent at parameter `q` along a blade polyline.
#[inline]
fn poly_point(pts: &[(f32, f32)], n_seg: usize, q: f32) -> (f32, f32, f32, f32) {
    let x = clamp(q, 0.0, 1.0) * n_seg as f32;
    let k = (x.floor() as usize).min(n_seg.saturating_sub(1));
    let f = x - k as f32;
    let (ax, ay) = pts[k];
    let (bx, by) = pts[k + 1];
    let dx = bx - ax;
    let dy = by - ay;
    let inv = 1.0 / (dx * dx + dy * dy).sqrt().max(1e-4);
    (ax + dx * f, ay + dy * f, dx * inv, dy * inv)
}

/// Draw the whole meadow into `hdr` (internal supersampled resolution).
pub(crate) fn draw_grass(
    hdr: &mut [f32],
    iw: usize,
    ih: usize,
    t: f32,
    seed: u64,
    p: &SceneParams,
) {
    let iw_f = iw as f32;
    let ih_f = ih as f32;
    let w_hu = iw_f / ih_f;

    // Time phases (all wrapped for precision, even at huge |t|).
    let tw = if p.wind_speed > 0.0 {
        let period = WIND_PERIOD as f64;
        let rem = ((t as f64) * (p.wind_speed as f64)).rem_euclid(period);
        if t.is_finite() {
            (rem / period) as f32
        } else {
            0.0
        }
    } else {
        0.0
    };
    let pfrac = time_phase(t, POOL_PERIOD);

    let tnorm = growth_time(t, p);
    let cov_frame = coverage_at(tnorm);

    // Seed-derived layout phases.
    let mut srng = Rng::new(mix64(seed ^ HORIZON_SALT));
    let hph1 = srng.next_f32();
    let hph2 = srng.next_f32();
    let gph = Rng::new(mix64(seed ^ BLADE_SALT)).next_f32();
    let off1 = srng.range(0.0, 40.0);
    let off2 = srng.range(0.0, 40.0);
    let off3 = srng.range(0.0, 40.0);
    let off4 = srng.range(0.0, 40.0);

    let dir = if p.wind_bias < 0.0 { -1.0 } else { 1.0 };

    // Horizon silhouette per internal column (pixels).
    let mut hcols = vec![0.0f32; iw];
    for (x, hc) in hcols.iter_mut().enumerate() {
        let u = (x as f32 + 0.5) / iw_f;
        *hc = horizon_at(u, hph1, hph2) * ih_f;
    }

    let mut fb = FrameBuf { buf: hdr, iw, ih };
    fill_ground(
        &mut fb,
        &hcols,
        p,
        cov_frame,
        pfrac,
        [off1, off2, off3, off4],
    );

    // ---- Blades -----------------------------------------------------------
    // Three layers: a wispy fringe hugging the horizon, a dense understory of
    // short turf blades, and tall wind-swept main blades carrying long arcs,
    // feathery plumes and elongated glints.
    let layer_scale = p.density * (w_hu / 2.0);
    let n_fringe = (N_FRINGE_BLADES * layer_scale).round() as usize;
    let n_under = (N_UNDER_BLADES * layer_scale).round() as usize;
    let n_main = (N_MAIN_BLADES * layer_scale).round() as usize;
    let n_total = (n_fringe + n_under + n_main).clamp(32, 14_000);
    let n_fringe_eff = n_fringe.min(n_total);
    let n_under_end = (n_fringe + n_under).min(n_total);
    let mut rng = Rng::new(mix64(seed ^ BLADE_SALT));
    let mut pts = [(0.0f32, 0.0f32); 10];
    let tip_floor = TIP_MIN_HU * ih_f;

    for idx in 0..n_total {
        let fringe = idx < n_fringe_eff;
        let under = !fringe && idx < n_under_end;
        let rx = rng.next_f32();
        let rs = rng.next_f32();
        let r_len = rng.next_f32();
        let r_lean = rng.next_f32();
        let r_curl = rng.next_f32();
        let r_sc = rng.next_f32();
        let r_hook = rng.next_f32();
        let r_flip = rng.next_f32();
        let r_tint = rng.next_f32();
        let r_bright = rng.next_f32();
        let rd = rng.next_f32();
        let ru = rng.next_f32();
        let r_w = rng.next_f32();
        let r_fl = rng.next_f32();
        let r_fl2 = rng.next_f32();
        let r_plume = rng.next_f32();
        let r_glint = rng.next_f32();
        let r_blue = rng.next_f32();
        let r_b2 = rng.next_f32();
        let r_b3 = rng.next_f32();

        let xu = rx;
        let s_top = if fringe {
            -0.026 + 0.300 * rs
        } else if under {
            -0.006 + 1.045 * rs
        } else {
            -0.022 + 1.085 * rs
        };
        let s = clamp(s_top, 0.0, 1.0);
        let col_i = ((xu * iw_f) as usize).min(iw - 1);
        let hpx = hcols[col_i];
        let x0 = xu * iw_f;
        let y0 = hpx + s_top * (ih_f - hpx);

        let f = 0.20 + 0.80 * s.powf(1.15);
        let g = blade_growth(tnorm, xu, s, rd, ru);

        // Wind fields.
        let g_root = gust(xu, s, tw, dir, gph);
        let g_tip = gust(
            xu + 0.035 * dir * (0.4 + f),
            (s + 0.07).min(1.0),
            tw,
            dir,
            gph + 0.11,
        );
        let flutter = 0.62 * (TAU * (3.0 * dir * tw + r_fl)).sin()
            + 0.38 * (TAU * (5.0 * dir * tw + r_fl2)).sin();

        let young_lean = 0.35 + 0.65 * g;
        let lean_scale = if fringe {
            0.84
        } else if under {
            0.78
        } else {
            1.0
        };
        let theta0 =
            (0.44 * p.wind_bias + 0.46 * (r_lean * 2.0 - 1.0) + p.wind_sway * 0.46 * g_root)
                * young_lean
                * lean_scale;
        let mut curl_ind = 0.20 + 1.15 * r_curl;
        if r_flip < 0.18 {
            curl_ind *= -0.70; // counter-curling blades
        }
        let sway_t = p.wind_sway * 0.78 * g_tip;
        let flut = p.wind_sway * 0.18 * flutter;
        let curl_scale = if fringe {
            0.78
        } else if under {
            0.72
        } else {
            1.0
        };
        let dtheta = (curl_ind + 0.40 * p.wind_bias + sway_t + flut)
            * (0.20 + 0.80 * g)
            * (0.62 + 0.38 * f)
            * curl_scale;
        let shape_scale = if fringe {
            0.62
        } else if under {
            0.50
        } else {
            1.0
        };
        let s_amp = (r_sc * 2.0 - 1.0)
            * 0.74
            * (0.90 + 0.25 * p.wind_sway.min(2.0))
            * (0.30 + 0.70 * g)
            * (0.6 + 0.4 * f)
            * shape_scale;
        let hook = (r_hook * 2.0 - 1.0) * 0.62 * (0.30 + 0.70 * g) * (0.5 + 0.5 * f) * shape_scale;

        // Geometry.
        let len_rand = if fringe {
            0.68 * (0.70 + 0.65 * r_len)
        } else if under {
            0.42 * (0.70 + 0.65 * r_len)
        } else {
            0.70 + 0.60 * r_len
        };
        let len_grow = if fringe || under {
            0.30 + 0.70 * g
        } else {
            0.24 + 0.76 * g
        };
        let l = LMAX_HU * f * p.grass_height * len_rand * len_grow * ih_f;
        if l < 0.32 {
            continue;
        }
        let width_layer = if under { 0.92 } else { 1.0 };
        let r0 = ((0.0040 + 0.0024 * f) * (0.72 + 0.58 * r_w) * width_layer * ih_f).max(0.42);
        let seg_px = if fringe {
            3.6
        } else if under {
            4.4
        } else {
            3.8
        };
        let max_seg = if fringe {
            5
        } else if under {
            4
        } else {
            8
        };
        let n_seg = ((l / seg_px).round() as usize).clamp(2, max_seg);

        pts[0] = (x0, y0);
        let step = l / n_seg as f32;
        for k in 0..n_seg {
            let qm = (k as f32 + 0.5) / n_seg as f32;
            let th = theta0 + dtheta * qm + s_amp * (PI * qm).sin() + hook * qm * qm * qm;
            let (px, py) = pts[k];
            pts[k + 1] = (px + step * th.sin(), py - step * th.cos());
        }

        // Keep tips below the moons: compress the blade if it climbs too high.
        let mut min_y = y0;
        for pt in pts.iter().take(n_seg + 1).skip(1) {
            min_y = min_y.min(pt.1);
        }
        if min_y < tip_floor && y0 > tip_floor {
            let k = (y0 - tip_floor) / (y0 - min_y);
            for pt in pts.iter_mut().take(n_seg + 1).skip(1) {
                pt.1 = y0 - (y0 - pt.1) * k;
            }
        }

        // Emission & colour.
        let e_base = if fringe {
            0.070 + 1.50 * r_bright.powf(3.0)
        } else if under {
            0.10 + 0.95 * r_bright.powf(2.4)
        } else {
            0.050 + 1.60 * r_bright.powf(3.2)
        };
        let d_fac = if fringe {
            0.74 + 0.28 * s
        } else {
            0.58 + 0.68 * s.powf(0.9)
        };
        let g_fac = 0.22 + 0.78 * g.powf(1.35);
        let (pool_f, band) = pool_at(xu, s, pfrac, p.light_pool);
        // Blades catch a little more light as gust fronts sweep through them.
        let gust_light = 0.86 + 0.28 * g_root;
        let layer_emit = if fringe {
            0.86
        } else if under {
            UNDER_EMIT
        } else {
            1.0
        };
        // Lift the foreground so the bottom rows of the carpet stay luminous.
        let fg_lift = if fringe {
            1.0
        } else {
            0.72 + 0.68 * smoothstep(0.55, 0.98, s)
        };
        let e_tot = e_base
            * d_fac
            * g_fac
            * p.glow
            * EMIT_BLADE
            * pool_f
            * gust_light
            * layer_emit
            * fg_lift;
        let band_fg = if fringe {
            band
        } else {
            band * (0.35 + 0.65 * smoothstep(0.25, 0.85, s))
        };
        let layer_tint = if under { 0.80 } else { 1.0 };
        let r_ratio = (0.038 + 0.098 * r_tint * r_tint)
            * (0.65 + 0.35 * g)
            * (0.86 + 0.62 * band)
            * layer_tint;
        let b_ratio = 0.0022 + 0.0055 * r_blue * r_blue;

        for k in 0..n_seg {
            let q = (k as f32 + 0.5) / n_seg as f32;
            let prof = 0.58 + 0.40 * q + 0.40 * q * q * q * q * q;
            let tipwarm = 1.0 + 0.34 * q * q * q;
            let inten = e_tot * prof;
            let col = [inten * r_ratio * tipwarm, inten, inten * b_ratio];
            let rr = (r0 * (1.04 - 0.46 * q)).max(0.42);
            fb.splat_segment(pts[k], pts[k + 1], rr, col, (k == 0, k == n_seg - 1));
        }

        if under {
            continue;
        }

        // Feathery seed plume / ear: several short barbs along the upper stem,
        // angled forward toward the tip on alternating sides.
        let plume_grow = smoothstep(0.28, 0.85, g);
        if !fringe && r_plume < PLUME_FRACTION && plume_grow > 0.02 {
            let nb = 2 + (r_b3 * 2.99) as usize; // 2..=4 barbs
            let side0 = if r_b2 < 0.5 { 1.0 } else { -1.0 };
            for j in 0..nb {
                let fj = (j as f32 + 0.6) / (nb as f32 + 0.4);
                let qj = 0.66 + 0.34 * fj;
                let (px, py, tx, ty) = poly_point(&pts, n_seg, qj);
                let ang = ty.atan2(tx);
                let side = if j % 2 == 0 { side0 } else { -side0 };
                let frac = (r_b2 * (j as f32 * 2.7 + 1.3)).fract();
                let bang = ang + side * (0.42 + 0.42 * frac);
                let blen = l * (0.075 + 0.070 * frac) * (1.05 - 0.35 * fj) * plume_grow;
                if blen < 0.35 {
                    continue;
                }
                let rr_loc = (r0 * (1.04 - 0.46 * qj) * 0.68).max(0.42);
                let e_b = e_tot * (0.62 + 0.35 * qj) * (0.55 + 0.60 * frac) * plume_grow;
                let col = [e_b * r_ratio * 1.35, e_b, e_b * b_ratio];
                let bn = (px + blen * bang.cos(), py + blen * bang.sin());
                fb.splat_segment((px, py), bn, rr_loc, col, (true, true));
            }
        }

        // Elongated glint: a brighter sliver along the blade's own tangent
        // (never a round dot), peaking where the light pool passes.
        let glint_grow = if fringe {
            smoothstep(0.40, 0.88, g)
        } else {
            smoothstep(0.45, 0.92, g)
        };
        let glint_thresh = if fringe { 0.40 } else { GLINT_FRACTION };
        if r_glint < glint_thresh && glint_grow > 0.01 {
            let r1 = (r_b2 * 3.7 + 0.31).fract();
            let r2 = (r_b3 * 5.3 + 0.17).fract();
            let (ga, gb) = if r1 < 0.62 {
                // Along the last segment, from ~25% to the tip.
                let tip = pts[n_seg];
                let prev = pts[n_seg - 1];
                ((lerp(prev.0, tip.0, 0.25), lerp(prev.1, tip.1, 0.25)), tip)
            } else {
                // Along the outer upper curve (the previous segment).
                let k = n_seg.saturating_sub(2);
                let a = pts[k];
                let b = pts[k + 1];
                (
                    (lerp(a.0, b.0, 0.18), lerp(a.1, b.1, 0.18)),
                    (lerp(a.0, b.0, 0.94), lerp(a.1, b.1, 0.94)),
                )
            };
            let e_gl = e_tot * (1.30 + 1.20 * r2) * glint_grow * (0.78 + 0.60 * band_fg) * 1.22;
            let rr_gl = (r0 * 0.82).max(0.42);
            let col = [
                e_gl * (r_ratio * 1.45 + 0.040),
                e_gl,
                e_gl * (b_ratio + 0.0015),
            ];
            fb.splat_segment(ga, gb, rr_gl, col, (true, true));
        }
    }
}

/// Dark turf gradient inside the field plus the soft dark-green ridge haze
/// just above the horizon.
fn fill_ground(
    fb: &mut FrameBuf,
    hcols: &[f32],
    p: &SceneParams,
    cov: f32,
    pfrac: f32,
    offs: [f32; 4],
) {
    let iw = fb.iw;
    let ih = fb.ih;
    let iw_f = iw as f32;
    let ih_f = ih as f32;
    let glow_g = 0.25 + 0.75 * p.glow;
    let cov_g = 0.16 + 0.84 * cov.powf(1.1);
    let cov_h = cov.powf(1.5);
    let haze_scale = (0.018 * ih_f).max(0.35);
    let buf = &mut *fb.buf;

    for y in 0..ih {
        let yc = y as f32 + 0.5;
        let row = y * iw;
        for (x, &hpx) in hcols.iter().enumerate() {
            let dy = yc - hpx;
            let u = (x as f32 + 0.5) / iw_f;
            let idx = (row + x) * 3;
            if dy >= 0.0 {
                let s = clamp(dy / (ih_f - hpx).max(1e-3), 0.0, 1.0);
                let n1 = fbm2(u * 3.4 + offs[0], s * 2.6 + offs[1]);
                let n2 = value_noise(u * 14.0 + offs[2], s * 11.0 + offs[3]);
                let blotch = 0.62 + 0.58 * n1 + 0.25 * (n2 - 0.5);
                let depth = 0.70 + 0.50 * s * (0.55 + 0.45 * s.sqrt());
                let (pf, band) = pool_at(u, s, pfrac, p.light_pool);
                let mut g = GROUND_G * blotch * depth * pf * glow_g * cov_g;
                // Patchy lit rim along the top of the field, strongest in the pool.
                let rim = (-s / 0.045).exp()
                    * (0.25 + 0.90 * band)
                    * (0.35 + 0.90 * value_noise(u * 23.0 + offs[2], 0.37 + offs[3]));
                g += RIM_G * rim * cov.powf(1.2) * glow_g * pf.min(1.6) * 0.80;
                buf[idx] += g * 0.055;
                buf[idx + 1] += g;
                buf[idx + 2] += g * 0.012;
            } else {
                // Faint dark-green ridge silhouette with a height that breathes
                // along the horizon.
                let hs =
                    haze_scale * (0.55 + 0.85 * value_noise(u * 6.3 + offs[0], 11.3 + offs[1]));
                let xr = -dy / hs;
                if xr < 3.4 && cov_h > 0.0 {
                    let hz = (-xr).exp();
                    let n = fbm2(u * 4.6 + offs[0], 0.37 + offs[1]);
                    let (pf, _) = pool_at(u, 0.03, pfrac, p.light_pool);
                    let g = HAZE_G
                        * hz
                        * (0.25 + 1.05 * n)
                        * cov_h
                        * glow_g
                        * (0.65 + 0.35 * pf.min(1.5));
                    buf[idx] += g * 0.050;
                    buf[idx + 1] += g;
                    buf[idx + 2] += g * 0.012;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Preset;

    #[test]
    fn coverage_endpoints_and_monotonicity() {
        assert_eq!(coverage_at(0.0), 0.0);
        assert_eq!(coverage_at(-1.0), 0.0);
        assert_eq!(coverage_at(0.95), 1.0);
        assert_eq!(coverage_at(1.5), 1.0);
        let mut prev = 0.0;
        for i in 0..=400 {
            let tn = i as f32 * 0.005;
            let c = coverage_at(tn);
            assert!((0.0..=1.0).contains(&c), "coverage out of range: {c}");
            assert!(
                c >= prev - 1e-6,
                "coverage decreased at tn={tn}: {c} < {prev}"
            );
            prev = c;
        }
    }

    #[test]
    fn coverage_smooth_and_matches_quadrature() {
        // Sample mean over a dense grid of the actual blade_growth function
        // should agree with coverage_at.
        let tn = 0.45;
        let (n, mut sum) = (40usize, 0.0f32);
        for iu in 0..n {
            let xu = (iu as f32 + 0.5) / n as f32;
            for is in 0..n {
                let s = (is as f32 + 0.5) / n as f32;
                for id in 0..6 {
                    let rd = (id as f32 + 0.5) / 6.0;
                    for ir in 0..6 {
                        let ru = (ir as f32 + 0.5) / 6.0;
                        sum += blade_growth(tn, xu, s, rd, ru);
                    }
                }
            }
        }
        let mean = sum / (n * n * 6 * 6) as f32;
        let approx = coverage_at(tn);
        assert!(
            (mean - approx).abs() < 0.02,
            "coverage_at={approx} dense mean={mean}"
        );
    }

    #[test]
    fn blade_growth_bounds() {
        let tn = 0.5;
        for &(xu, s) in &[(0.0, 1.0), (0.5, 0.5), (1.0, 0.0)] {
            let g = blade_growth(tn, xu, s, 0.5, 0.5);
            assert!((0.0..=1.0).contains(&g));
            assert_eq!(blade_growth(0.0, xu, s, 0.5, 0.5), 0.0);
            assert_eq!(blade_growth(1.0, xu, s, 1.0, 1.0), 1.0);
            assert_eq!(blade_growth(-3.0, xu, s, 0.0, 0.0), 0.0);
        }
    }

    #[test]
    fn growth_wave_starts_left_and_foreground() {
        let (tn, rd, ru) = (0.20, 0.5, 0.5);
        let left = blade_growth(tn, 0.15, 0.5, rd, ru);
        let right = blade_growth(tn, 0.85, 0.5, rd, ru);
        assert!(
            left > right,
            "growth should start on the left: {left} vs {right}"
        );
        let low = blade_growth(tn, 0.5, 0.9, rd, ru);
        let high = blade_growth(tn, 0.5, 0.1, rd, ru);
        assert!(
            low > high,
            "growth should start in the foreground: {low} vs {high}"
        );
    }

    #[test]
    fn horizon_in_reference_band() {
        for i in 0..=100 {
            let u = i as f32 / 100.0;
            for &(p1, p2) in &[(0.0, 0.0), (0.37, 0.81), (0.9, 0.2)] {
                let h = horizon_at(u, p1, p2);
                assert!((0.655..=0.738).contains(&h), "horizon {h} out of band");
            }
        }
    }

    #[test]
    fn pool_light_is_bounded_and_uniform_when_off() {
        assert_eq!(pool_at(0.5, 0.5, 0.3, 0.0), (1.0, 0.60));
        let mut mn = f32::INFINITY;
        let mut mx = f32::NEG_INFINITY;
        for t in 0..=10 {
            for u in 0..=10 {
                for s in 0..=10 {
                    let (f, b) = pool_at(u as f32 / 10.0, s as f32 / 10.0, t as f32 / 10.0, 1.0);
                    assert!((0.12..=6.2).contains(&f));
                    assert!((0.0..=1.4).contains(&b));
                    mn = mn.min(f);
                    mx = mx.max(f);
                }
            }
        }
        assert!(mx - mn > 1.5, "light pool should create real contrast");
        // Stronger light_pool => at least as much contrast.
        let (lo, _) = pool_at(0.7, 0.8, 0.08, 0.0);
        let (mid, _) = pool_at(0.7, 0.8, 0.08, 1.0);
        let (hi, _) = pool_at(0.7, 0.8, 0.08, 2.0);
        assert_eq!(lo, 1.0);
        assert!(hi > mid && mid > 1.0);
    }

    #[test]
    fn poly_point_tracks_blade_polyline() {
        let pts = [(0.0, 0.0), (0.0, -4.0), (4.0, -4.0)];
        let (x, y, tx, ty) = poly_point(&pts, 2, 0.0);
        assert!((x - 0.0).abs() < 1e-5 && (y - 0.0).abs() < 1e-5);
        assert!((tx - 0.0).abs() < 1e-5 && (ty + 1.0).abs() < 1e-5);
        let (x, y, tx, ty) = poly_point(&pts, 2, 0.75);
        assert!((x - 2.0).abs() < 1e-5 && (y + 4.0).abs() < 1e-5);
        assert!((tx - 1.0).abs() < 1e-5 && ty.abs() < 1e-5);
        let (x, y, _, _) = poly_point(&pts, 2, 2.0);
        assert!((x - 4.0).abs() < 1e-5 && (y + 4.0).abs() < 1e-5);
    }

    #[test]
    fn presets_change_coverage_timing() {
        let d = SceneParams::default();
        let faster = Preset::Tempest.params();
        assert!(
            super::super::growth_coverage(1.0, &faster) > super::super::growth_coverage(1.0, &d)
        );
    }
}
