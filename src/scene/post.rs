//! Output stage: supersample resolve, bloom, filmic tonemap and sRGB encode.

use super::noise::clamp;
use super::rng::hash3_01;
use crate::frame::{Frame, Rgb};

/// Gain applied to the blurred bloom buffer before adding it to the frame.
const BLOOM_GAIN: f32 = 1.0;
/// Soft bright-pass threshold and knee for the bloom source.
const BLOOM_THRESHOLD: f32 = 0.10;
const BLOOM_KNEE: f32 = 0.35;
/// Relative weights of the tight and wide bloom blurs.
const TIGHT_WEIGHT: f32 = 0.70;
const WIDE_WEIGHT: f32 = 0.38;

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
/// The bright-pass and both gaussian blurs run at half resolution; the result
/// is bilinearly upsampled and added on top of `lin`.
pub(crate) fn add_bloom(lin: &mut [f32], w: usize, h: usize, amount: f32) {
    if amount <= 0.0 || w < 2 || h < 2 {
        return;
    }
    let bw = w.div_ceil(2);
    let bh = h.div_ceil(2);
    let n = bw * bh;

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
                    let t = clamp((m - BLOOM_THRESHOLD) / BLOOM_KNEE, 0.0, 1.0);
                    let wgt = t * t * (3.0 - 2.0 * t);
                    acc[0] += r * wgt;
                    acc[1] += g * wgt;
                    acc[2] += b * wgt;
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

    let sigma_tight = (0.0050 * h as f32).max(0.55);
    let sigma_wide = (0.0140 * h as f32).max(1.2);
    let mut tmp = vec![0.0f32; n * 3];
    let mut tight = vec![0.0f32; n * 3];
    let mut wide = vec![0.0f32; n * 3];
    gaussian_blur(&bright, &mut tmp, &mut tight, bw, bh, sigma_tight);
    gaussian_blur(&bright, &mut tmp, &mut wide, bw, bh, sigma_wide);

    let inv_scale = BLOOM_GAIN * amount;
    let tw = TIGHT_WEIGHT;
    let ww = WIDE_WEIGHT;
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
                let tv = t0 + (t1 - t0) * fy;
                let w0 = wide[i00 + c] + (wide[i10 + c] - wide[i00 + c]) * fx;
                let w1 = wide[i01 + c] + (wide[i11 + c] - wide[i01 + c]) * fx;
                let wv = w0 + (w1 - w0) * fy;
                lin[o + c] += (tv * tw + wv * ww) * inv_scale;
            }
        }
    }
}

/// Separable gaussian blur of a 3-channel RGB f32 buffer with clamped edges.
fn gaussian_blur(src: &[f32], tmp: &mut [f32], dst: &mut [f32], w: usize, h: usize, sigma: f32) {
    let radius = ((2.6 * sigma).ceil() as usize).max(1);
    let mut kernel = vec![0.0f32; radius * 2 + 1];
    let inv = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0f32;
    for (i, k) in kernel.iter_mut().enumerate() {
        let d = i as f32 - radius as f32;
        *k = (-d * d * inv).exp();
        sum += *k;
    }
    let inv_sum = 1.0 / sum;
    for k in &mut kernel {
        *k *= inv_sum;
    }

    // Horizontal: src -> tmp.
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sx =
                    (x as isize + ki as isize - radius as isize).clamp(0, w as isize - 1) as usize;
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
    // Vertical: tmp -> dst.
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy =
                    (y as isize + ki as isize - radius as isize).clamp(0, h as isize - 1) as usize;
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
pub(crate) fn tonemap_to_frame(lin: &[f32], w: u32, h: u32, seed: u64) -> Frame {
    let mut frame = Frame::new(w, h);
    let wu = w as usize;
    let pixels = frame.pixels_mut();
    for y in 0..h as usize {
        for x in 0..wu {
            let i = (y * wu + x) * 3;
            let d = hash3_01(x as i32, y as i32, seed);
            let mut out = [0u8; 3];
            for c in 0..3 {
                let v = tonemap(lin[i + c]);
                let s = srgb_encode(v) * 255.0 + (d[c] - 0.5);
                out[c] = s.round().clamp(0.0, 255.0) as u8;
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
        assert!(p.g > 180 && p.g < 225);
        // Deterministic.
        let f3 = tonemap_to_frame(&lin2, 4, 2, 5);
        assert_eq!(f2, f3);
    }
}
