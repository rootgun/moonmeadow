//! Small math, phase-wrapping and value-noise helpers used by the scene.

/// Clamp `x` to `[lo, hi]`.
#[inline]
pub(crate) fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// Hermite smoothstep between `e0` and `e1` (`e0 < e1`).
#[inline]
pub(crate) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Linear interpolation.
#[inline]
pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Normalized phase in `[0, 1)` for a time `t` (seconds) and a period.
///
/// Uses `f64::rem_euclid` on the time cast to `f64` so that negative and very
/// large `t` are both well defined and wraparound is seamless. Non-finite
/// input maps to phase `0`.
#[inline]
pub(crate) fn time_phase(t: f32, period: f32) -> f32 {
    if !t.is_finite() || period <= 0.0 {
        return 0.0;
    }
    let p = period as f64;
    let rem = (t as f64).rem_euclid(p);
    (rem / p) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_and_clamp_behave() {
        assert_eq!(smoothstep(0.0, 1.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 0.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 1.0), 1.0);
        assert_eq!(smoothstep(0.0, 1.0, 5.0), 1.0);
        assert!((smoothstep(0.0, 1.0, 0.5) - 0.5).abs() < 1e-6);
        let mut prev = -1.0;
        for i in 0..=50 {
            let v = smoothstep(-2.0, 3.0, -3.0 + i as f32 * 0.15);
            assert!(v >= prev, "smoothstep must be monotone");
            prev = v;
        }
        assert_eq!(clamp(-1.0, 0.0, 2.0), 0.0);
        assert_eq!(clamp(3.0, 0.0, 2.0), 2.0);
        assert_eq!(clamp(1.0, 0.0, 2.0), 1.0);
    }

    #[test]
    fn time_phase_handles_negative_huge_and_nan() {
        assert_eq!(time_phase(0.0, 4.0), 0.0);
        assert!((time_phase(1.0, 4.0) - 0.25).abs() < 1e-6);
        assert!((time_phase(-1.0, 4.0) - 0.75).abs() < 1e-6);
        assert!((time_phase(4000.25, 4.0) - 0.0625).abs() < 1e-5);
        for t in [-1.0e9, -0.1, 1.0e9, 3.0e38, f32::NAN, f32::INFINITY] {
            let p = time_phase(t, 4.0);
            assert!((0.0..1.0).contains(&p), "bad phase {p} for t={t}");
        }
        assert_eq!(time_phase(f32::NAN, 4.0), 0.0);
    }
}
