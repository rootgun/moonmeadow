//! Output stage: supersample resolve, bloom, filmic tonemap and sRGB encode.

use super::noise::clamp;
use super::rng::hash3_01;
use crate::frame::{Frame, Rgb};

/// Gain applied to the blurred bloom buffer before adding it to the frame.
const BLOOM_GAIN: f32 = 1.0;
/// Soft bright-pass threshold and knee for the bloom source.
const BLOOM_THRESHOLD: f32 = 0.13;
const BLOOM_KNEE: f32 = 0.42;
/// Relative weights of the tight and wide bloom blurs.
const TIGHT_WEIGHT: f32 = 0.60;
const WIDE_WEIGHT: f32 = 0.16;

/// Box-downsample the internal `(iw = w*s, ih = h*s)` linear HDR buffer into
/// an output-resolution linear buffer.
pub(crate) fn resolve(src: &[f32], w: usize, h: usize, s: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h * 3];
    if s <= 1 {
        out.copy_from_slice(src);
        return out;
    }
    let iw = w * s;
    let inv = 1.0 / (s * s) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for sy in 0..s {
                let row = (y * s + sy) * iw + x * s;
                for sx in 0..s {
                    let i = (row + sx) * 3;
                    acc[0] += src[i];
                    acc[1] += src[i + 1];
                    acc[2] += src[i + 2];
                }
            }
            let o = (y * w + x) * 3;
            out[o] = acc[0] * inv;
            out[o + 1] = acc[1] * inv;
            out[o + 2] = acc[2] * inv;
        }
    }
    out
}

/// Add soft bloom to an output-resolution linear buffer, in place.
///
/// The bright-pass and both gaussian blurs run at half resolution; the
/// combined result is bilinearly upsampled and added on top of `lin`.
pub(crate) fn add_bloom(lin: &mut [f32], w: usize, h: usize, amount: f32) {
    if amount <= 0.0 || w < 2 || h < 2 {
        return;
    }
    let bw = w.div_ceil(2);
    let bh = h.div_ceil(2);
    let n = bw * bh;
    let inv_knee = 1.0 / BLOOM_KNEE;

    // Bright-pass at half resolution (2x2 box average per half-res pixel).
    let mut bright = vec![0.0f32; n * 3];
    for by in 0..bh {
        for bx in 0..bw {
            let mut acc = [0.0f32; 3];
            let mut cnt = 0.0f32;
            for oy in 0..2 {
                let y = by * 2 + oy;
                if y >= h {
                    continue;
                }
                for ox in 0..2 {
                    let x = bx * 2 + ox;
                    if x >= w {
                        continue;
                    }
                    let i = (y * w + x) * 3;
                    let (r, g, b) = (lin[i].max(0.0), lin[i + 1].max(0.0), lin[i + 2].max(0.0));
                    let m = r.max(g).max(b);
                    if m > BLOOM_THRESHOLD {
                        let t = clamp((m - BLOOM_THRESHOLD) * inv_knee, 0.0, 1.0);
                        let wgt = t * t * (3.0 - 2.0 * t);
                        acc[0] += r * wgt;
                        acc[1] += g * wgt;
                        acc[2] += b * wgt;
                    }
                    cnt += 1.0;
                }
            }
            let inv = 1.0 / cnt;
            let o = (by * bw + bx) * 3;
            bright[o] = acc[0] * inv;
            bright[o + 1] = acc[1] * inv;
            bright[o + 2] = acc[2] * inv;
        }
    }

    let sigma_tight = (0.0045 * h as f32).max(0.50);
    let sigma_wide = (0.0100 * h as f32).max(1.0);
    let mut tmp = vec![0.0f32; n * 3];
    let mut tight = vec![0.0f32; n * 3];
    let mut wide = vec![0.0f32; n * 3];
    gaussian_blur(&bright, &mut tmp, &mut tight, bw, bh, sigma_tight);
    gaussian_blur(&bright, &mut tmp, &mut wide, bw, bh, sigma_wide);

    // Combine the two scales once at half resolution, then upsample a single
    // buffer with bilinear filtering.
    let tw = TIGHT_WEIGHT;
    let ww = WIDE_WEIGHT;
    let inv_scale = BLOOM_GAIN * amount;
    for i in 0..n * 3 {
        tight[i] = (tight[i] * tw + wide[i] * ww) * inv_scale;
    }
    let max_x = (bw - 1) as f32;
    let max_y = (bh - 1) as f32;
    for y in 0..h {
        let hy = ((y as f32 + 0.5) * 0.5 - 0.25).clamp(0.0, max_y);
        let y0 = hy.floor() as usize;
        let y1 = (y0 + 1).min(bh - 1);
        let fy = hy - y0 as f32;
        for x in 0..w {
            let hx = ((x as f32 + 0.5) * 0.5 - 0.25).clamp(0.0, max_x);
            let x0 = hx.floor() as usize;
            let x1 = (x0 + 1).min(bw - 1);
            let fx = hx - x0 as f32;
            let i00 = (y0 * bw + x0) * 3;
            let i10 = (y0 * bw + x1) * 3;
            let i01 = (y1 * bw + x0) * 3;
            let i11 = (y1 * bw + x1) * 3;
            let o = (y * w + x) * 3;
            for c in 0..3 {
                let t0 = tight[i00 + c] + (tight[i10 + c] - tight[i00 + c]) * fx;
                let t1 = tight[i01 + c] + (tight[i11 + c] - tight[i01 + c]) * fx;
                lin[o + c] += t0 + (t1 - t0) * fy;
            }
        }
    }
}

/// Separable gaussian blur of a 3-channel RGB f32 buffer with clamped edges.
fn gaussian_blur(src: &[f32], tmp: &mut [f32], dst: &mut [f32], w: usize, h: usize, sigma: f32) {
    const MAX_RADIUS: usize = 64;
    let radius = ((2.6 * sigma).ceil() as usize).clamp(1, MAX_RADIUS);
    let mut kernel = [0.0f32; MAX_RADIUS * 2 + 1];
    let klen = radius * 2 + 1;
    let inv = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0f32;
    for (i, k) in kernel.iter_mut().take(klen).enumerate() {
        let d = i as f32 - radius as f32;
        *k = (-d * d * inv).exp();
        sum += *k;
    }
    let inv_sum = 1.0 / sum;
    for k in kernel.iter_mut().take(klen) {
        *k *= inv_sum;
    }
    let kern = &kernel[..klen];

    // Horizontal: src -> tmp.
    for y in 0..h {
        let row = y * w;
        if w > radius * 2 {
            // Left border.
            for x in 0..radius {
                let mut acc = [0.0f32; 3];
                for (ki, &kv) in kern.iter().enumerate() {
                    let sx = (x + ki).saturating_sub(radius);
                    let i = (row + sx) * 3;
                    acc[0] += src[i] * kv;
                    acc[1] += src[i + 1] * kv;
                    acc[2] += src[i + 2] * kv;
                }
                let o = (row + x) * 3;
                tmp[o] = acc[0];
                tmp[o + 1] = acc[1];
                tmp[o + 2] = acc[2];
            }
            // Interior: no clamping.
            for x in radius..w - radius {
                let mut acc = [0.0f32; 3];
                let base = (row + x - radius) * 3;
                for (ki, &kv) in kern.iter().enumerate() {
                    let i = base + ki * 3;
                    acc[0] += src[i] * kv;
                    acc[1] += src[i + 1] * kv;
                    acc[2] += src[i + 2] * kv;
                }
                let o = (row + x) * 3;
                tmp[o] = acc[0];
                tmp[o + 1] = acc[1];
                tmp[o + 2] = acc[2];
            }
            // Right border.
            for x in w - radius..w {
                let mut acc = [0.0f32; 3];
                for (ki, &kv) in kern.iter().enumerate() {
                    let sx = (x + ki - radius).min(w - 1);
                    let i = (row + sx) * 3;
                    acc[0] += src[i] * kv;
                    acc[1] += src[i + 1] * kv;
                    acc[2] += src[i + 2] * kv;
                }
                let o = (row + x) * 3;
                tmp[o] = acc[0];
                tmp[o + 1] = acc[1];
                tmp[o + 2] = acc[2];
            }
        } else {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                for (ki, &kv) in kern.iter().enumerate() {
                    let sx = (x + ki).saturating_sub(radius).min(w - 1);
                    let i = (row + sx) * 3;
                    acc[0] += src[i] * kv;
                    acc[1] += src[i + 1] * kv;
                    acc[2] += src[i + 2] * kv;
                }
                let o = (row + x) * 3;
                tmp[o] = acc[0];
                tmp[o + 1] = acc[1];
                tmp[o + 2] = acc[2];
            }
        }
    }
    // Vertical: tmp -> dst.
    for y in 0..h {
        let interior = h > radius * 2 && y >= radius && y < h - radius;
        if interior {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                let base = (y - radius) * w + x;
                for (ki, &kv) in kern.iter().enumerate() {
                    let i = (base + ki * w) * 3;
                    acc[0] += tmp[i] * kv;
                    acc[1] += tmp[i + 1] * kv;
                    acc[2] += tmp[i + 2] * kv;
                }
                let o = (y * w + x) * 3;
                dst[o] = acc[0];
                dst[o + 1] = acc[1];
                dst[o + 2] = acc[2];
            }
        } else {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                for (ki, &kv) in kern.iter().enumerate() {
                    let sy = (y + ki).saturating_sub(radius).min(h - 1);
                    let i = (sy * w + x) * 3;
                    acc[0] += tmp[i] * kv;
                    acc[1] += tmp[i + 1] * kv;
                    acc[2] += tmp[i + 2] * kv;
                }
                let o = (y * w + x) * 3;
                dst[o] = acc[0];
                dst[o + 1] = acc[1];
                dst[o + 2] = acc[2];
            }
        }
    }
}

/// Filmic shoulder: `x -> 1 - exp(-x)`.
#[inline]
pub(crate) fn tonemap(x: f32) -> f32 {
    if x <= 0.0 { 0.0 } else { 1.0 - (-x).exp() }
}

/// Linear -> sRGB transfer function, `[0, 1] -> [0, 1]`.
#[inline]
pub(crate) fn srgb_encode(v: f32) -> f32 {
    if v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Tonemap, sRGB-encode and dither a linear buffer into an 8-bit frame.
///
/// Uses one combined tonemap+sRGB lookup table indexed by `sqrt(x)` (fine
/// resolution in the shadows, saturating cleanly in the highlights) plus a
/// 1-LSB dither.
pub(crate) fn tonemap_to_frame(lin: &[f32], w: u32, h: u32, seed: u64) -> Frame {
    const LUT_N: usize = 1024;
    const X0: f32 = 0.003;
    const XMAX: f32 = 8.0;
    let lut: [f32; LUT_N + 1] = std::array::from_fn(|i| {
        let t = i as f32 / LUT_N as f32;
        let x = X0 + t * t * (XMAX - X0);
        srgb_encode(tonemap(x)) * 255.0
    });
    let inv_range = 1.0 / (XMAX - X0);
    let nf = LUT_N as f32;
    let mut frame = Frame::new(w, h);
    let wu = w as usize;
    let pixels = frame.pixels_mut();
    for y in 0..h as usize {
        for x in 0..wu {
            let i = (y * wu + x) * 3;
            let d = hash3_01(x as i32, y as i32, seed);
            let mut out = [0u8; 3];
            for c in 0..3 {
                let xv = lin[i + c];
                let s = if xv <= 0.0 {
                    0.0
                } else if xv < X0 {
                    // Cubic Taylor of 1 - e^-x; sRGB is linear this close to 0.
                    let y = xv - 0.5 * xv * xv + xv * xv * xv * (1.0 / 6.0);
                    y * 12.92 * 255.0
                } else {
                    let u = ((xv.min(XMAX) - X0) * inv_range).sqrt() * nf;
                    let idx = (u as usize).min(LUT_N - 1);
                    let frac = u - idx as f32;
                    lut[idx] + (lut[idx + 1] - lut[idx]) * frac
                };
                let sd = s + (d[c] - 0.5);
                out[c] = sd.round().clamp(0.0, 255.0) as u8;
            }
            pixels[y * wu + x] = Rgb::new(out[0], out[1], out[2]);
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tonemap_and_srgb_stay_bounded() {
        for &x in &[-1.0f32, 0.0, 0.01, 0.5, 1.0, 3.0, 10.0, 100.0] {
            let t = tonemap(x);
            assert!((0.0..=1.0).contains(&t), "tonemap({x}) = {t}");
            let s = srgb_encode(t);
            assert!((0.0..=1.0).contains(&s), "srgb({t}) = {s}");
        }
        assert_eq!(tonemap(0.0), 0.0);
        assert_eq!(srgb_encode(0.0), 0.0);
        assert!(srgb_encode(1.0) >= 0.999);
        assert!((srgb_encode(0.5) - 0.735).abs() < 0.01);
    }

    #[test]
    fn resolve_averages_supersamples() {
        // 2x2 output, s=2: each output pixel averages a 2x2 block.
        let src: Vec<f32> = (0..(4 * 4 * 3)).map(|i| i as f32).collect();
        let out = resolve(&src, 2, 2, 2);
        assert_eq!(out.len(), 2 * 2 * 3);
        // Channel 0 of pixel (0,0) averages sources (0,0), (1,0), (0,1), (1,1).
        let e = (src[0] + src[3] + src[12] + src[15]) / 4.0;
        assert!((out[0] - e).abs() < 1e-5);
        // 1x path is a plain copy.
        let same = resolve(&src[..12], 2, 2, 1);
        assert_eq!(same, src[..12].to_vec());
    }

    #[test]
    fn bloom_conserves_darkness_and_adds_light() {
        let (w, h) = (32usize, 16usize);
        let mut lin = vec![0.0f32; w * h * 3];
        add_bloom(&mut lin, w, h, 1.0);
        assert!(
            lin.iter().all(|v| *v == 0.0),
            "bloom must not lift pure black"
        );
        // A single bright pixel spreads a little light into neighbours.
        lin[(8 * w + 16) * 3 + 1] = 2.0;
        let before = lin.clone();
        add_bloom(&mut lin, w, h, 1.0);
        let centre = lin[(8 * w + 16) * 3 + 1];
        let neighbour = lin[(8 * w + 17) * 3 + 1];
        assert!(centre > before[(8 * w + 16) * 3 + 1]);
        assert!(neighbour > 0.0);
        // Monotone in bloom amount.
        let mut lin_b = before.clone();
        add_bloom(&mut lin_b, w, h, 2.0);
        assert!(lin_b[(8 * w + 17) * 3 + 1] > neighbour);
        // Zero amount is a no-op.
        let mut lin0 = before.clone();
        add_bloom(&mut lin0, w, h, 0.0);
        assert_eq!(lin0, before);
    }

    #[test]
    fn tonemap_frame_dithers_black_to_black() {
        let lin = vec![0.0f32; 8 * 4 * 3];
        let f = tonemap_to_frame(&lin, 8, 4, 123);
        assert!(f.pixels().iter().all(|p| *p == Rgb::BLACK));
        // Mid-grey and clipping behaviour.
        let mut lin2 = vec![1.0f32; 4 * 2 * 3];
        lin2[0] = 100.0;
        let f2 = tonemap_to_frame(&lin2, 4, 2, 5);
        assert!(f2.pixel(0, 0).r >= 250);
        let p = f2.pixel(2, 1);
        assert!(p.g > 180 && p.g < 225, "smoke green {p:?}");
        // Deterministic.
        let f3 = tonemap_to_frame(&lin2, 4, 2, 5);
        assert_eq!(f2, f3);
        // LUT accuracy across the range (ignoring the +/-0.5 dither).
        for i in 0..300 {
            let x = i as f32 * 0.03;
            let mut l = vec![x; 3];
            let fr = tonemap_to_frame(&l, 1, 1, 7);
            let got = fr.pixel(0, 0).g as f32;
            let want = srgb_encode(tonemap(x)) * 255.0;
            assert!(
                (got - want).abs() <= 1.0,
                "lut mismatch at x={x}: got {got} want {want}"
            );
            l.clear();
        }
    }
}
