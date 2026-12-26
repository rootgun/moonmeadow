//! The night meadow: growth, wind, a fibrous under-canopy, micro-blades,
//! hero blades with plumes, elongated glints, and the travelling light pool.
//!
//! Everything is accumulated additively in linear light into the internal
//! supersampled HDR buffer. Geometry is expressed in "height units" (1 hu =
//! frame height) so the composition is resolution independent.
//!
//! There are no round splats anywhere in the meadow: every sparkle is a thin
//! glint or barb aligned with the blade / fibre flow.

use super::noise::{clamp, lerp, smoothstep, time_phase};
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

// ---- Density / look tuning constants ---------------------------------------
/// Sparse wispy tips that break the horizon silhouette.
const N_WISP_BLADES: f32 = 270.0;
/// Cheap 1-2 segment hair-thin micro blades.
const N_MICRO_BLADES: f32 = 4600.0;
/// Long, wind-swept hero blades carrying arcs, plumes and glints.
const N_MAIN_BLADES: f32 = 880.0;
const LMAX_MAIN_HU: f32 = 0.245;
const LMAX_MICRO_HU: f32 = 0.132;
const EMIT_MAIN: f32 = 0.050;
const EMIT_MICRO: f32 = 0.0235;
const EMIT_WISP: f32 = 0.052;
const FIBER_G: f32 = 0.0155;
const GROUND_G: f32 = 0.0003;
const HAZE_G: f32 = 0.013;
const RIM_G: f32 = 0.0052;
const TIP_MIN_HU: f32 = 0.52;
const PLUME_FRACTION: f32 = 0.50;
const GLINT_FRACTION: f32 = 0.30;
/// Above this internal pixel count blade counts are scaled down (LOD).
const LOD_AREA: f32 = 120_000.0;

const FIBER_CELLS: usize = 128;
const FIBER_SAMPLES: usize = 16;
const FIBER_LUT_N: usize = FIBER_CELLS * FIBER_SAMPLES;
const SIN_N: usize = 2048;
const FIBER_SALT: u64 = 0x6B1D_4E93_2C7A_F015;

const BLADE_SALT: u64 = 0x51A7_3C1D_9B2E_4F05;
const HORIZON_SALT: u64 = 0x2F6E_1A8B_7C4D_3311;

/// Horizon silhouette y (in height units) at normalized x `u`.
///
/// Organic, seed-varied rolling hills: y ≈ 0.655–0.738 with a mean around 0.70.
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

/// Travelling gust field in roughly `[-1, 1]` (sine-LUT version).
///
/// `u` = normalized x, `s` = root depth, `tw` = wind phase in `[0, 1)` (already
/// multiplied by `wind_speed`), `dir` = wind travel direction (+1 right),
/// `ph` = seed phase in `[0, 1)`.
#[inline]
fn gust(tab: &[f32; SIN_N], u: f32, s: f32, tw: f32, dir: f32, ph: f32) -> f32 {
    let p1 = 1.45 * u + 0.23 * s - dir * tw + 0.37 * ph;
    let p2 = 2.85 * u - 0.55 * s - 2.0 * dir * tw + 0.31 + 0.17 * ph;
    let p3 = 5.10 * u + 0.90 * s - 3.0 * dir * tw + 0.67 - 0.11 * ph;
    0.58 * scyc(tab, p1) + 0.27 * scyc(tab, p2) + 0.15 * scyc(tab, p3)
}

/// `x^0.9` for `x` in `[0, 1]` without a `powf` call.
#[inline]
fn pow09(x: f32) -> f32 {
    let r = x.sqrt();
    r * (0.12 + r * (0.936 - 0.056 * r))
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
    let sw = smoothstep(0.52, 0.98, s); // foreground band weight
    let sw_f = smoothstep(0.50, 0.92, s); // band centre drifts toward centre in fg

    // Broad slanted band: right-centre in the upper field, drifting across the
    // centre-right foreground over the 1.9 s cycle.
    let cx_top = 0.780 + 0.030 * (ph + 0.5).cos();
    let cx_fg = 0.625 + 0.065 * (ph - 0.50).cos();
    let cx = cx_top * (1.0 - sw_f) + cx_fg * sw_f;
    let dx = (xu - cx) / 0.235;
    let b1 = (-dx * dx).exp();

    // Horizon ridge, always right-of-centre, strong in the dim phase.
    let rcx = 0.655 + 0.04 * (ph + 1.6).cos();
    let drx = (xu - rcx) / 0.28;
    let ds = (s - 0.10) / 0.16;
    let ridge = (-drx * drx).exp() * (-ds * ds).exp();

    let b1w = b1 * (0.02 + 1.10 * p0) * (0.30 + 0.70 * sw);
    let ridgew = ridge * (0.03 + 10.20 * (1.0 - p0));
    let glow_w = 0.10 * (0.5 + 0.5 * sw);

    let xfloor = 0.14 + 0.20 * (1.0 - p0);
    let x = (b1w + ridgew + glow_w * p0 + 0.05).max(xfloor);
    let band = clamp(b1w * 1.25 + ridgew * 0.42, 0.0, 1.4);
    let global = 0.66 + 0.42 * p0;
    let base_w = 0.84 + 0.14 * sw;
    // In the dim phase the mid-field sits in deep shadow between the lit
    // foreground and the glowing horizon ridge.
    let dim_trim =
        1.0 - 0.54 * (1.0 - p0) * smoothstep(0.14, 0.34, s) * (1.0 - smoothstep(0.66, 0.90, s));
    let factor = global * dim_trim * (base_w + lp * 1.75 * (x - 0.48));
    (clamp(factor, 0.12, 12.0), band)
}

/// Internal HDR target for additive splats.
struct FrameBuf<'a> {
    buf: &'a mut [f32],
    iw: usize,
    ih: usize,
}

impl FrameBuf<'_> {
    /// Single-segment splat (no joint windowing): row-sliced capsule.
    #[inline]
    fn splat_capsule(&mut self, a: (f32, f32), b: (f32, f32), r: f32, col: [f32; 3]) {
        self.splat_windowed::<false, false>(a, b, r, col);
    }

    /// Chained blade segment; `ends = (first, last)` selects the along-track
    /// joint cross-fade windows.
    #[inline]
    fn splat_segment(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        r: f32,
        col: [f32; 3],
        ends: (bool, bool),
    ) {
        match ends {
            (true, true) => self.splat_windowed::<false, false>(a, b, r, col),
            (true, false) => self.splat_windowed::<false, true>(a, b, r, col),
            (false, true) => self.splat_windowed::<true, false>(a, b, r, col),
            (false, false) => self.splat_windowed::<true, true>(a, b, r, col),
        }
    }

    /// Additive anti-aliased line segment. `JOINT_A` / `JOINT_B` enable the
    /// cross-fade window at the start / end (chained blade segments).
    ///
    /// Rows are clipped to the exact capsule slice (strip + end caps), which
    /// skips most of the empty bounding-box corners of diagonal segments.
    #[inline]
    fn splat_windowed<const JOINT_A: bool, const JOINT_B: bool>(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        r: f32,
        col: [f32; 3],
    ) {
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
        let c = 0.60 + 0.40 * r;
        let reach = r + 0.5;
        let reach2 = reach * reach;
        let windowed = JOINT_A || JOINT_B;

        let xmin = a.0.min(b.0) - reach;
        let xmax = a.0.max(b.0) + reach;
        let ymin = a.1.min(b.1);
        let ymax = a.1.max(b.1);
        let y_lo = ((ymin - reach - 0.5 - 1e-3).ceil() as i32).max(0);
        let y_hi = ((ymax + reach - 0.5 + 1e-3).floor() as i32).min(ih as i32 - 1);
        if y_lo > y_hi {
            return;
        }
        let full_x0 = ((xmin - 0.5 - 1e-3).ceil() as i32).max(0);
        let full_x1 = ((xmax - 0.5 + 1e-3).floor() as i32).min(iw as i32 - 1);
        if full_x0 > full_x1 {
            return;
        }

        let verticalish = dy.abs() >= 0.30 * len;
        let inv_dy = if dy.abs() > 1e-4 { 1.0 / dy } else { 0.0 };
        let strip_half = reach * len * inv_dy.abs();

        let inv_len2 = 1.0 / len2;
        let inv_2c = 1.0 / (2.0 * c);
        let cr = col[0];
        let cg = col[1];
        let cb = col[2];
        let buf = &mut *self.buf;

        for yi in y_lo..=y_hi {
            let py = yi as f32 + 0.5;
            let (x0, x1) = if verticalish {
                // Infinite-strip slice; extra pixels near the ends are rejected
                // by the exact distance test below.
                let xline = a.0 + dx * (py - a.1) * inv_dy;
                let mut lo = xline - strip_half;
                let mut hi = xline + strip_half;
                let da = py - a.1;
                if da.abs() <= reach && da * da < reach2 {
                    let w = (reach2 - da * da).sqrt();
                    lo = lo.min(a.0 - w);
                    hi = hi.max(a.0 + w);
                }
                let db = py - b.1;
                if db.abs() <= reach && db * db < reach2 {
                    let w = (reach2 - db * db).sqrt();
                    lo = lo.min(b.0 - w);
                    hi = hi.max(b.0 + w);
                }
                if lo > hi {
                    continue;
                }
                (
                    ((lo - 0.5 - 1e-3).ceil() as i32).max(0),
                    ((hi - 0.5 + 1e-3).floor() as i32).min(iw as i32 - 1),
                )
            } else {
                (full_x0, full_x1)
            };
            if x0 > x1 {
                continue;
            }
            let oy = py - a.1;
            let row = yi as usize * iw;
            for xi in x0..=x1 {
                let px = xi as f32 + 0.5;
                let ox = px - a.0;
                let dot = ox * dx + oy * dy;
                let t_un = dot * inv_len2;
                let d2 = if t_un <= 0.0 {
                    ox * ox + oy * oy
                } else if t_un >= 1.0 {
                    let ex = px - b.0;
                    let ey = py - b.1;
                    ex * ex + ey * ey
                } else {
                    let cross = ox * dy - oy * dx;
                    cross * cross * inv_len2
                };
                let mut cov = (reach - d2.sqrt()).clamp(0.0, 1.0);
                if windowed {
                    let along = (t_un - 0.5) * len;
                    if JOINT_A {
                        cov *= clamp((along + hl + c) * inv_2c, 0.0, 1.0);
                    }
                    if JOINT_B {
                        cov *= clamp((hl + c - along) * inv_2c, 0.0, 1.0);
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

// ---- Fibrous under-canopy tables -------------------------------------------

/// Sampled sine table (one cycle across [`SIN_N`] entries) for cheap waves.
#[inline]
fn scyc(tab: &[f32; SIN_N], phase_cycles: f32) -> f32 {
    let i = (((phase_cycles * SIN_N as f32) as i32) as usize) & (SIN_N - 1);
    tab[i]
}

/// One-dimensional strand profile + per-strand brightness, repeated over
/// [`FIBER_CELLS`] cells of [`FIBER_SAMPLES`] samples each.
fn build_fiber_table(seed: u64) -> ([f32; FIBER_LUT_N], [f32; FIBER_CELLS]) {
    let mut lut = [0.0f32; FIBER_LUT_N];
    let mut phases = [0.0f32; FIBER_CELLS];
    let mut rng = Rng::new(mix64(seed ^ FIBER_SALT));
    for (cell, ph) in phases.iter_mut().enumerate() {
        let h = rng.next_f32();
        *ph = rng.next_f32();
        // Many thin dim strands, a few bright ones.
        let amp = 0.20 + 1.35 * h * h;
        for j in 0..FIBER_SAMPLES {
            let f = (j as f32 + 0.5) / FIBER_SAMPLES as f32;
            let t = 1.0 - (2.0 * f - 1.0).abs();
            let ridge = t * t * (3.0 - 2.0 * t);
            lut[cell * FIBER_SAMPLES + j] = amp * ridge;
        }
    }
    let mean = lut.iter().sum::<f32>() / FIBER_LUT_N as f32;
    let k = 0.55 / mean.max(1e-4);
    for v in &mut lut {
        *v *= k;
    }
    (lut, phases)
}

/// Sample the strand table at `x` (in strand cells); returns `(value, phase)`.
#[inline]
fn sample_fiber(lut: &[f32; FIBER_LUT_N], phases: &[f32; FIBER_CELLS], x: f32) -> (f32, f32) {
    let inv_cells = 1.0 / FIBER_CELLS as f32;
    let xm = x - (x * inv_cells).floor() * FIBER_CELLS as f32;
    let cell = (xm as usize) & (FIBER_CELLS - 1);
    let t = xm * FIBER_SAMPLES as f32;
    let i0 = (t as usize).min(FIBER_LUT_N - 1);
    let i1 = (i0 + 1) & (FIBER_LUT_N - 1);
    let f = t - i0 as f32;
    (lut[i0] + (lut[i1] - lut[i0]) * f, phases[cell])
}

/// State passed to the under-canopy pass.
struct Canopy<'a> {
    p: &'a SceneParams,
    tw: f32,
    pfrac: f32,
    dir: f32,
    gph: f32,
    cov: f32,
    grow_fiber: f32,
    glow_g: f32,
    w_hu: f32,
    fiber_k: f32,
    use_fine: bool,
    lut: &'a [f32; FIBER_LUT_N],
    phases: &'a [f32; FIBER_CELLS],
    sin_tab: &'a [f32; SIN_N],
    offs: [f32; 4],
}

/// Pixels for ground, fibrous under-canopy and the horizon haze / ridge.
fn fill_canopy(fb: &mut FrameBuf, hcols: &[f32], c: &Canopy) {
    let iw = fb.iw;
    let ih = fb.ih;
    let iw_f = iw as f32;
    let ih_f = ih as f32;
    let p = c.p;
    let cov_g = 0.40 + 0.60 * c.cov.powf(1.1);
    let cov_rim = c.cov.powf(1.2);
    let cov_h = c.cov.powf(1.5);
    let haze_scale = (0.018 * ih_f).max(0.35);
    let offs = c.offs;
    let sin_tab = c.sin_tab;
    let lut = c.lut;
    let phases = c.phases;
    let use_fiber = c.grow_fiber > 0.002;
    let depth_scale = 1.0 / c.w_hu;
    let lp = p.light_pool;
    let buf = &mut *fb.buf;

    // Anything further above the horizon than this is pure black void.
    let sky_cut = -(haze_scale * 1.60 * 3.4);
    for y in 0..ih {
        let yc = y as f32 + 0.5;
        let row = y * iw;
        for (x, &hpx) in hcols.iter().enumerate() {
            let dy = yc - hpx;
            let u = (x as f32 + 0.5) / iw_f;
            let idx = (row + x) * 3;
            if dy >= 0.0 {
                let s = clamp(dy / (ih_f - hpx).max(1e-3), 0.0, 1.0);
                let blotch = (0.66
                    + 0.34 * scyc(sin_tab, 1.3 * u + 0.9 * s + offs[0])
                    + 0.22 * scyc(sin_tab, 3.1 * u - 0.7 * s + offs[1])
                    + 0.14 * scyc(sin_tab, 6.7 * u + 2.3 * s + offs[2]))
                .max(0.15);
                let depth = 0.70 + 0.50 * s * (0.55 + 0.45 * s.sqrt());
                let (pf, band) = pool_at(u, s, c.pfrac, lp);
                let mut g = GROUND_G * blotch * depth * pf * c.glow_g * cov_g;
                // Patchy lit rim along the top of the field, strongest in the pool.
                if s < 0.22 {
                    let rim_n = (0.55
                        + 0.55 * scyc(sin_tab, 9.0 * u + offs[2])
                        + 0.25 * scyc(sin_tab, 4.1 * u + 1.3 * s + offs[3]))
                    .max(0.1);
                    let rim = (-s / 0.045).exp() * (0.25 + 0.90 * band) * rim_n;
                    g += RIM_G * rim * cov_rim * c.glow_g * pf.min(1.6) * 0.80;
                }

                if use_fiber {
                    // Fibrous flow-aligned under-canopy: countless hair-thin
                    // strands combed along the wind bend field.
                    let g1 =
                        0.58 * scyc(
                            sin_tab,
                            1.45 * u + 0.23 * s - c.dir * c.tw + 0.37 * c.gph + 0.55,
                        ) + 0.27
                            * scyc(
                                sin_tab,
                                2.85 * u - 0.55 * s - 2.0 * c.dir * c.tw + 0.31 + 0.17 * c.gph,
                            )
                            + 0.15
                                * scyc(
                                    sin_tab,
                                    5.10 * u + 0.90 * s - 3.0 * c.dir * c.tw + 0.67 - 0.11 * c.gph,
                                );
                    let gust_w = 0.5 + 0.5 * g1;
                    let tan_f = 0.58 * p.wind_bias + c.dir * p.wind_sway * (0.16 + 0.48 * gust_w);
                    let s125 = s * s.sqrt().sqrt();
                    let disp = 0.24 * tan_f * s125 * depth_scale;
                    // Perspective: strands are denser near the horizon.
                    let dens = 1.26 - 0.46 * s;
                    let base_x = (u - disp) * c.fiber_k * dens;
                    // Short-wavelength jitter breaks long ribbons into clumpy runs.
                    let warp =
                        0.62 * scyc(
                            sin_tab,
                            7.3 * u + 3.1 * s + c.gph + 0.41 + 0.5 * c.dir * c.tw,
                        ) + 0.52 * scyc(sin_tab, 4.1 * u + 9.7 * s + 0.23 + 2.0 * c.gph);

                    let (va, pha) = sample_fiber(lut, phases, base_x + warp);
                    let run_a = 0.5
                        + 0.5
                            * scyc(
                                sin_tab,
                                13.0 * s
                                    + 3.0 * pha
                                    + 0.55 * scyc(sin_tab, 4.3 * u + 1.7 * s + c.gph),
                            );
                    let env_a = 0.045 + 0.955 * smoothstep(0.12, 0.72, run_a);
                    let (vb, phb) = sample_fiber(lut, phases, base_x * 0.617 + 41.3 + 0.6 * warp);
                    let run_b =
                        0.5 + 0.5 * scyc(sin_tab, 9.5 * s + 3.0 * phb + 0.37 + 0.5 * c.dir * c.tw);
                    let env_b = 0.045 + 0.955 * smoothstep(0.15, 0.75, run_b);
                    let mut fiber = va * env_a + 0.60 * vb * env_b;
                    if c.use_fine {
                        let (vc, phc) =
                            sample_fiber(lut, phases, base_x * 1.53 + 17.9 - 0.5 * warp);
                        let run_c = 0.5 + 0.5 * scyc(sin_tab, 16.0 * s + 2.7 * phc + 0.71 + c.gph);
                        let env_c = 0.10 + 0.90 * smoothstep(0.16, 0.74, run_c);
                        fiber += 0.36 * vc * env_c;
                    }

                    let clump = (0.42
                        + 0.36 * scyc(sin_tab, 1.9 * u + 1.3 * s + c.gph + 0.5 * c.dir * c.tw)
                        + 0.28 * scyc(sin_tab, 3.7 * u - 1.6 * s - c.dir * c.tw + 0.33))
                    .max(0.04);
                    let gust_b = 0.74 + 0.42 * gust_w;
                    let edge = if s > 0.14 {
                        1.0
                    } else {
                        smoothstep(
                            0.0,
                            0.065,
                            s - 0.026 * scyc(sin_tab, 3.3 * u + 0.19 + c.gph),
                        )
                    };
                    let depth_f = 0.55 + 0.45 * s;
                    // Quiet substrate: dim grainy strands, only gently lit by
                    // the pool so the crisp blades carry the highlights.
                    let fiber_c = fiber * (0.55 + 0.65 * fiber);
                    let em_f = FIBER_G
                        * fiber_c
                        * clump
                        * gust_b
                        * edge
                        * depth_f
                        * c.grow_fiber
                        * c.glow_g
                        * pf.sqrt();
                    g += em_f;
                    let r_ratio_f = 0.070 + 0.030 * band + 0.020 * (1.0 - s);
                    buf[idx] += em_f * r_ratio_f;
                    buf[idx + 1] += em_f;
                    buf[idx + 2] += em_f * 0.014;
                }

                buf[idx] += g * 0.055;
                buf[idx + 1] += g;
                buf[idx + 2] += g * 0.012;
            } else {
                // Faint dark-green ridge silhouette with a height that breathes
                // along the horizon.
                if dy < sky_cut || cov_h <= 0.0 {
                    continue;
                }
                let hs = haze_scale
                    * (0.92
                        + 0.44 * scyc(sin_tab, 3.1 * u + offs[0])
                        + 0.22 * scyc(sin_tab, 7.3 * u + offs[1]));
                let xr = -dy / hs.max(0.2);
                if xr < 3.4 {
                    let hz = (-xr).exp();
                    let n = 0.5
                        + 0.32 * scyc(sin_tab, 2.3 * u + offs[0])
                        + 0.20 * scyc(sin_tab, 5.3 * u + 1.7 * xr + offs[1]);
                    let (pf, _) = pool_at(u, 0.03, c.pfrac, lp);
                    let g = HAZE_G
                        * hz
                        * (0.25 + 1.05 * n)
                        * cov_h
                        * c.glow_g
                        * (0.65 + 0.35 * pf.min(1.5));
                    buf[idx] += g * 0.050;
                    buf[idx + 1] += g;
                    buf[idx + 2] += g * 0.012;
                }
            }
        }
    }
}

/// Draw the fibrous under-canopy, turf, rim and horizon haze at output
/// resolution (added to the resolved linear buffer).
pub(crate) fn draw_canopy(lin: &mut [f32], w: usize, h: usize, t: f32, seed: u64, p: &SceneParams) {
    let w_f = w as f32;
    let h_f = h as f32;
    let w_hu = w_f / h_f;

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
    let cov_frame = coverage_at(growth_time(t, p));
    let grow_fiber = smoothstep(0.02, 0.84, cov_frame).powf(0.9);

    let mut srng = Rng::new(mix64(seed ^ HORIZON_SALT));
    let hph1 = srng.next_f32();
    let hph2 = srng.next_f32();
    let gph = Rng::new(mix64(seed ^ BLADE_SALT)).next_f32();
    let off1 = srng.range(0.0, 40.0);
    let off2 = srng.range(0.0, 40.0);
    let off3 = srng.range(0.0, 40.0);
    let off4 = srng.range(0.0, 40.0);
    let dir = if p.wind_bias < 0.0 { -1.0 } else { 1.0 };

    let mut hcols = vec![0.0f32; w];
    for (x, hc) in hcols.iter_mut().enumerate() {
        let u = (x as f32 + 0.5) / w_f;
        *hc = horizon_at(u, hph1, hph2) * h_f;
    }

    let sin_tab: [f32; SIN_N] = std::array::from_fn(|i| (i as f32 * (TAU / SIN_N as f32)).sin());
    let (fiber_lut, strand_ph) = build_fiber_table(seed);
    // Output-resolution strand spacing (kept above Nyquist).
    let lam_out = (0.0105 * h_f).max(1.9);
    let fiber_k = w_f / lam_out;
    let use_fine = false;
    let glow_g = 0.25 + 0.75 * p.glow;
    let mut fb = FrameBuf {
        buf: lin,
        iw: w,
        ih: h,
    };
    let canopy = Canopy {
        p,
        tw,
        pfrac,
        dir,
        gph,
        cov: cov_frame,
        grow_fiber,
        glow_g,
        w_hu,
        fiber_k,
        use_fine,
        lut: &fiber_lut,
        phases: &strand_ph,
        sin_tab: &sin_tab,
        offs: [off1, off2, off3, off4],
    };
    fill_canopy(&mut fb, &hcols, &canopy);
}

/// Draw the blade layers (wisps, micro-blades, hero blades with plumes and
/// glints) additively into the internal supersampled HDR buffer.
pub(crate) fn draw_blades(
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

    // Seed-derived layout phases.
    let mut srng = Rng::new(mix64(seed ^ HORIZON_SALT));
    let hph1 = srng.next_f32();
    let hph2 = srng.next_f32();
    let gph = Rng::new(mix64(seed ^ BLADE_SALT)).next_f32();
    let dir = if p.wind_bias < 0.0 { -1.0 } else { 1.0 };

    // Horizon silhouette per internal column (pixels).
    let mut hcols = vec![0.0f32; iw];
    for (x, hc) in hcols.iter_mut().enumerate() {
        let u = (x as f32 + 0.5) / iw_f;
        *hc = horizon_at(u, hph1, hph2) * ih_f;
    }

    let sin_tab: [f32; SIN_N] = std::array::from_fn(|i| (i as f32 * (TAU / SIN_N as f32)).sin());
    let mut fb = FrameBuf { buf: hdr, iw, ih };

    // ---- Blade layers ------------------------------------------------------
    // LOD: scale blade counts down on very large frames so cost stays bounded.
    let lod = ((LOD_AREA / (iw * ih) as f32).sqrt()).clamp(0.35, 1.0);
    let layer_scale = p.density * (w_hu / 2.0) * lod;
    let n_wisp = (N_WISP_BLADES * layer_scale).round() as usize;
    let n_micro = (N_MICRO_BLADES * layer_scale).round() as usize;
    let n_main = (N_MAIN_BLADES * layer_scale).round() as usize;
    let n_total = (n_wisp + n_micro + n_main).clamp(48, 16_000);
    let wisp_end = n_wisp.min(n_total);
    let micro_end = (n_wisp + n_micro).min(n_total);
    let mut rng = Rng::new(mix64(seed ^ BLADE_SALT));
    let mut pts = [(0.0f32, 0.0f32); 10];
    let tip_floor = TIP_MIN_HU * ih_f;

    for idx in 0..n_total {
        let wisp = idx < wisp_end;
        let micro = !wisp && idx < micro_end;
        let main = !wisp && !micro;

        let (rx, rs) = rng.next_pair();
        let (r_len, r_lean) = rng.next_pair();
        let (r_curl, r_sc) = rng.next_pair();
        let (r_hook, r_flip) = rng.next_pair();
        let (r_tint, r_bright) = rng.next_pair();
        let (rd, ru) = rng.next_pair();
        let (r_w, r_fl) = rng.next_pair();
        let (r_fl2, r_plume) = rng.next_pair();
        let (r_glint, r_blue) = rng.next_pair();
        let (r_b2, r_b3) = rng.next_pair();

        let xu = rx;
        let s_top = if wisp {
            -0.040 + 0.280 * rs
        } else if micro {
            -0.004 + 1.060 * rs
        } else {
            -0.024 + 1.090 * rs
        };
        let s = clamp(s_top, 0.0, 1.0);
        let col_i = ((xu * iw_f) as usize).min(iw - 1);
        let hpx = hcols[col_i];
        let x0 = xu * iw_f;
        let y0 = hpx + s_top * (ih_f - hpx);

        let f = 0.20 + 0.80 * s * (0.62 + 0.38 * s.sqrt());
        let g = blade_growth(tnorm, xu, s, rd, ru);

        // Wind fields.
        let g_root = gust(&sin_tab, xu, s, tw, dir, gph);
        let g_tip = gust(
            &sin_tab,
            xu + 0.035 * dir * (0.4 + f),
            (s + 0.07).min(1.0),
            tw,
            dir,
            gph + 0.11,
        );
        let flutter = 0.62 * scyc(&sin_tab, 3.0 * dir * tw + r_fl)
            + 0.38 * scyc(&sin_tab, 5.0 * dir * tw + r_fl2);

        let young_lean = 0.35 + 0.65 * g;
        let lean_scale = if wisp {
            0.95
        } else if micro {
            0.92
        } else {
            1.0
        };
        // One-directional combed wind: the shared flow (prevailing bias plus
        // a travelling gust wave in [0, 1]) dominates; individual spread,
        // counter-curls and opposing hooks are kept small so whole swaths of
        // blades bend together toward the wind direction.
        let w_root = 0.5 + 0.5 * g_root;
        let w_tip = 0.5 + 0.5 * g_tip;
        let theta0 = (0.55 * p.wind_bias
            + 0.10 * (r_lean * 2.0 - 1.0)
            + dir * p.wind_sway * (0.10 + 0.26 * w_root))
            * young_lean
            * lean_scale;
        let flow_k = 0.40 + 0.60 * (p.wind_sway.min(1.5) / 1.5);
        let mut curl_ind = if main {
            0.12 + 0.46 * r_curl
        } else {
            0.10 + 0.40 * r_curl
        };
        if r_flip < 0.05 {
            curl_ind *= -0.30; // rare small counter-curl
        }
        let sway_t = dir * p.wind_sway * (0.10 + 0.52 * w_tip) * if main { 1.0 } else { 0.92 };
        let flut = dir * p.wind_sway * 0.07 * flutter;
        let curl_scale = if wisp {
            0.90
        } else if micro {
            0.95
        } else {
            1.0
        };
        let dtheta = (dir * curl_ind * flow_k + 0.40 * p.wind_bias + sway_t + flut)
            * (0.20 + 0.80 * g)
            * (0.64 + 0.36 * f)
            * curl_scale;
        let shape_scale = if wisp {
            0.66
        } else if micro {
            0.62
        } else {
            1.0
        };
        let s_amp = (r_sc * 2.0 - 1.0)
            * 0.24
            * (0.90 + 0.25 * p.wind_sway.min(2.0))
            * (0.30 + 0.70 * g)
            * (0.6 + 0.4 * f)
            * shape_scale;
        let hook = dir * (0.10 + 0.36 * r_hook) * (0.30 + 0.70 * g) * (0.5 + 0.5 * f) * shape_scale;

        // Geometry.
        let len_base = if wisp {
            1.80 * LMAX_MICRO_HU * (0.55 + 0.95 * r_len)
        } else if micro {
            LMAX_MICRO_HU * (0.55 + 0.95 * r_len)
        } else {
            LMAX_MAIN_HU * (0.68 + 0.62 * r_len)
        };
        let len_grow = if main {
            0.24 + 0.76 * g
        } else {
            0.28 + 0.72 * g
        };
        let l = len_base * f * p.grass_height * len_grow * ih_f;
        if l < 0.32 {
            continue;
        }
        let width_layer = if micro { 0.95 } else { 1.0 };
        let r0 = ((0.0021 + 0.0018 * f) * (0.75 + 0.55 * r_w) * width_layer * ih_f).max(0.42);
        let seg_px = if main {
            (0.035 * ih_f).clamp(3.6, 11.0)
        } else {
            (0.030 * ih_f).clamp(2.8, 6.4)
        };
        let n_seg = if main {
            ((l / seg_px).round() as usize).clamp(2, 8)
        } else if l > 0.112 * ih_f {
            3
        } else if l > 0.074 * ih_f {
            2
        } else {
            1
        };

        pts[0] = (x0, y0);
        let step = l / n_seg as f32;
        for k in 0..n_seg {
            let qm = (k as f32 + 0.5) / n_seg as f32;
            let th = theta0 + dtheta * qm + s_amp * (PI * qm).sin() + hook * qm * qm * qm;
            let (px, py) = pts[k];
            let thc = th * (1.0 / TAU);
            pts[k + 1] = (
                px + step * scyc(&sin_tab, thc),
                py - step * scyc(&sin_tab, thc + 0.25),
            );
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
        let rb = r_bright;
        let rb2 = rb * rb;
        let e_base = if wisp {
            0.10 + 0.95 * rb2 * (0.45 + 0.55 * rb.sqrt())
        } else if micro {
            0.002 + 1.72 * rb2 * pow09(rb)
        } else {
            0.001 + 2.60 * rb2 * rb * (0.55 + 0.45 * rb.sqrt())
        };
        let s90 = pow09(s);
        let d_fac = if wisp {
            0.86 + 0.22 * s
        } else if micro {
            0.60 + 0.64 * s90
        } else {
            0.60 + 0.66 * s90
        };
        let g_fac = 0.26 + 0.74 * g * (0.58 + 0.42 * g.sqrt());
        let (pool_f, band) = pool_at(xu, s, pfrac, p.light_pool);
        // Blades catch a little more light as gust fronts sweep through them.
        let gust_light = 0.74 + 0.42 * w_root;
        let layer_emit = if wisp {
            EMIT_WISP
        } else if micro {
            EMIT_MICRO
        } else {
            EMIT_MAIN
        };
        // Lift the foreground so the bottom rows of the carpet stay luminous.
        let p0_frame = 0.5 + 0.5 * (TAU * pfrac - 0.50).cos();
        let fg_lift = if wisp || micro {
            0.80 + (0.40 + 0.26 * p0_frame) * smoothstep(0.60, 1.0, s)
        } else {
            0.76 + (0.58 + 0.28 * p0_frame) * smoothstep(0.55, 0.98, s)
        };
        // Clumpy spatial envelope: brighter tufts with darker pockets between.
        let clump_b = (0.74
            + 0.28 * scyc(&sin_tab, 1.55 * xu + 0.95 * s + 4.0 * gph)
            + 0.22 * scyc(&sin_tab, 3.3 * xu - 1.25 * s + 0.31 + 7.0 * gph))
        .clamp(0.30, 1.35);
        let e_tot =
            e_base * d_fac * g_fac * p.glow * layer_emit * pool_f * gust_light * fg_lift * clump_b;
        let band_fg = if wisp {
            band
        } else {
            band * (0.35 + 0.65 * smoothstep(0.25, 0.85, s))
        };
        let layer_tint = if micro { 0.86 } else { 1.0 };
        let r_ratio = (0.038 + 0.098 * r_tint * r_tint)
            * (0.65 + 0.35 * g)
            * (0.86 + 0.62 * band)
            * layer_tint;
        let b_ratio = 0.0022 + 0.0055 * r_blue * r_blue;

        for k in 0..n_seg {
            let q = (k as f32 + 0.5) / n_seg as f32;
            let prof = if main {
                0.50 + 0.28 * q + 0.82 * q * q * q * q * q * q
            } else {
                0.55 + 0.68 * q
            };
            let tipwarm = 1.0 + 0.34 * q * q * q;
            let inten = e_tot * prof;
            let col = [inten * r_ratio * tipwarm, inten, inten * b_ratio];
            let rr = (r0 * (1.04 - 0.46 * q)).max(0.42);
            if n_seg == 1 {
                fb.splat_capsule(pts[0], pts[1], rr, col);
            } else {
                fb.splat_segment(pts[k], pts[k + 1], rr, col, (k == 0, k == n_seg - 1));
            }
        }

        if micro {
            // Thin elongated glint along the upper part of a micro blade:
            // makes the lit swath resolve into many bright razor strokes.
            let glint_grow = smoothstep(0.42, 0.90, g);
            let glint_p = 0.19 * (0.30 + 1.05 * band_fg);
            if l > 4.0 && r_glint < glint_p && glint_grow > 0.01 {
                let (ax, ay, _, _) = poly_point(&pts, n_seg, 0.40);
                let tip = pts[n_seg];
                let e_gl =
                    e_tot * (1.50 + 1.40 * r_b2) * glint_grow * (0.78 + 0.62 * band_fg) * 1.46;
                let rr_gl = (r0 * 0.76).max(0.42);
                let col = [
                    e_gl * (r_ratio * 1.5 + 0.045),
                    e_gl,
                    e_gl * (b_ratio + 0.002),
                ];
                fb.splat_segment((ax, ay), tip, rr_gl, col, (true, true));
            }
            continue;
        }
        if !main {
            continue;
        }

        // Feathery seed plume / ear: several short barbs along the upper stem,
        // angled forward toward the tip on alternating sides.
        let plume_grow = smoothstep(0.28, 0.85, g);
        if l > 5.0 && r_plume < PLUME_FRACTION && plume_grow > 0.02 {
            let nb = 2 + (r_b3 * if l > 0.14 * ih_f { 3.99 } else { 2.99 }) as usize;
            let side0 = if r_b2 < 0.5 { 1.0 } else { -1.0 };
            for j in 0..nb {
                let fj = (j as f32 + 0.6) / (nb as f32 + 0.4);
                let qj = 0.66 + 0.34 * fj;
                let (px, py, tx, ty) = poly_point(&pts, n_seg, qj);
                let ang = ty.atan2(tx);
                let side = if j % 2 == 0 { side0 } else { -side0 };
                let frac = (r_b2 * (j as f32 * 2.7 + 1.3)).fract();
                let bang = ang + side * (0.42 + 0.42 * frac);
                let blen = l * (0.085 + 0.075 * frac) * (1.05 - 0.35 * fj) * plume_grow;
                if blen < 0.35 {
                    continue;
                }
                let rr_loc = (r0 * (1.04 - 0.46 * qj) * 0.64).max(0.42);
                let e_b = e_tot * (0.70 + 0.40 * qj) * (0.58 + 0.58 * frac) * plume_grow;
                let col = [e_b * r_ratio * 1.35, e_b, e_b * b_ratio];
                let bc = bang * (1.0 / TAU);
                let bn = (
                    px + blen * scyc(&sin_tab, bc),
                    py + blen * scyc(&sin_tab, bc + 0.25),
                );
                fb.splat_segment((px, py), bn, rr_loc, col, (true, true));
            }
        }

        // Elongated glint: a brighter sliver along the blade's own tangent
        // (never a round dot), concentrated inside the lit swaths.
        let glint_grow = smoothstep(0.45, 0.92, g);
        let glint_p = GLINT_FRACTION * (0.34 + 1.00 * band_fg);
        if l > 4.0 && r_glint < glint_p && glint_grow > 0.01 {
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
            let e_gl = e_tot * (1.55 + 1.40 * r2) * glint_grow * (0.80 + 0.58 * band_fg) * 1.62;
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
                    assert!((0.12..=12.0).contains(&f));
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
    fn fibre_table_and_sine_wave_are_bounded() {
        let (lut, ph) = build_fiber_table(1234);
        let mn = lut.iter().cloned().fold(f32::INFINITY, f32::min);
        let mx = lut.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!(mn >= 0.0 && mx <= 3.0, "fibre LUT range {mn}..{mx}");
        let mean = lut.iter().sum::<f32>() / lut.len() as f32;
        assert!((0.3..0.8).contains(&mean), "fibre LUT mean {mean}");
        for &v in &ph {
            assert!((0.0..1.0).contains(&v));
        }
        for i in 0..50 {
            let x = i as f32 * 0.37 - 10.0;
            let (a, pa) = sample_fiber(&lut, &ph, x);
            let (b, pb) = sample_fiber(&lut, &ph, x);
            assert_eq!(a, b);
            assert_eq!(pa, pb);
            assert!((0.0..=3.0).contains(&a));
        }
        let sin_tab: [f32; SIN_N] =
            std::array::from_fn(|i| (i as f32 * (TAU / SIN_N as f32)).sin());
        for i in 0..100 {
            let v = scyc(&sin_tab, i as f32 * 0.13 - 4.0);
            assert!((-1.01..=1.01).contains(&v));
        }
    }

    #[test]
    fn row_sliced_splat_matches_bruteforce() {
        // Brute-force full-bbox reference for the additive capsule splat.
        fn brute(
            a: (f32, f32),
            b: (f32, f32),
            r: f32,
            col: [f32; 3],
            ends: (bool, bool),
        ) -> Vec<f32> {
            let (iw, ih) = (40usize, 24usize);
            let mut buf = vec![0.0f32; iw * ih * 3];
            let dx = b.0 - a.0;
            let dy = b.1 - a.1;
            let len2 = dx * dx + dy * dy;
            let len = len2.sqrt();
            let hl = 0.5 * len;
            let c = 0.60 + 0.40 * r;
            let reach = r + 0.5;
            let pad = reach + c + 1.0;
            for yi in 0..ih {
                for xi in 0..iw {
                    let px = xi as f32 + 0.5;
                    let py = yi as f32 + 0.5;
                    if px < a.0.min(b.0) - pad
                        || px > a.0.max(b.0) + pad
                        || py < a.1.min(b.1) - pad
                        || py > a.1.max(b.1) + pad
                    {
                        continue;
                    }
                    let ox = px - a.0;
                    let oy = py - a.1;
                    let t_un = (ox * dx + oy * dy) / len2;
                    let tc = t_un.clamp(0.0, 1.0);
                    let qx = ox - dx * tc;
                    let qy = oy - dy * tc;
                    let d = (qx * qx + qy * qy).sqrt();
                    let mut cov = (reach - d).min(1.0);
                    if cov <= 0.0 {
                        continue;
                    }
                    if !(ends.0 && ends.1) {
                        let along = (t_un - 0.5) * len;
                        let mut w = 1.0;
                        if !ends.0 {
                            w *= ((along + hl + c) / (2.0 * c)).clamp(0.0, 1.0);
                        }
                        if !ends.1 {
                            w *= ((hl + c - along) / (2.0 * c)).clamp(0.0, 1.0);
                        }
                        cov *= w;
                    }
                    let idx = (yi * iw + xi) * 3;
                    buf[idx] += col[0] * cov;
                    buf[idx + 1] += col[1] * cov;
                    buf[idx + 2] += col[2] * cov;
                }
            }
            buf
        }
        let mut rng = Rng::new(99);
        let col = [0.7f32, 1.3, 0.05];
        for _ in 0..200 {
            let a = (rng.range(2.0, 38.0), rng.range(2.0, 22.0));
            let ang = rng.range(0.0, TAU);
            let len = rng.range(0.5, 20.0);
            let b = (a.0 + ang.cos() * len, a.1 + ang.sin() * len);
            let r = rng.range(0.42, 1.8);
            let ends = (rng.next_f32() < 0.5, rng.next_f32() < 0.5);
            let mut got = vec![0.0f32; 40 * 24 * 3];
            let mut fb = FrameBuf {
                buf: &mut got,
                iw: 40,
                ih: 24,
            };
            fb.splat_segment(a, b, r, col, ends);
            let want = brute(a, b, r, col, ends);
            for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
                assert!(
                    (g - w).abs() < 1e-4,
                    "mismatch at {i}: got {g} want {w} (a={a:?} b={b:?} r={r} ends={ends:?})"
                );
            }
        }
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
