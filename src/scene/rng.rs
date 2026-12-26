//! Small deterministic PRNG and integer hashing helpers for the scene.
//!
//! SplitMix64 is used both as the streaming generator and (through [`mix64`])
//! as a stateless mixer. Nothing here touches global state, clocks or the
//! operating system's entropy.

/// SplitMix64 generator.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    /// Create a generator from a 64-bit seed.
    #[inline]
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Next raw 64-bit value.
    #[inline]
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix64(self.state)
    }

    /// Uniform float in `[0, 1)` with 24 bits of precision.
    #[inline]
    pub(crate) fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    }

    /// Two independent uniform floats in `[0, 1]` from one 64-bit draw.
    ///
    /// Each 32-bit half is scaled directly in `f32`; with probability ~2⁻²⁵ per
    /// half a value can round up to exactly `1.0`. Callers clamp where needed.
    #[inline]
    pub(crate) fn next_pair(&mut self) -> (f32, f32) {
        let v = self.next_u64();
        const K: f32 = 1.0 / 4_294_967_296.0;
        ((v & 0xFFFF_FFFF) as f32 * K, ((v >> 32) as f32) * K)
    }

    /// Uniform float in `[lo, hi)`.
    #[inline]
    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// SplitMix64's finalizer: a fast, high-quality 64-bit mixer.
#[inline]
pub(crate) fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Three uncorrelated uniform values in `[0, 1)` for dithering.
#[inline]
pub(crate) fn hash3_01(x: i32, y: i32, seed: u64) -> [f32; 3] {
    let key = (((x as u32 as u64) << 32) | (y as u32 as u64)) ^ seed ^ 0x9E37_79B9_7F4A_7C15;
    let a = mix64(key);
    let b = (a ^ (a >> 29)).wrapping_mul(0xD1B5_4A32_D192_ED03);
    const K: f32 = 1.0 / 16_777_216.0;
    [
        (a & 0xFF_FFFF) as f32 * K,
        ((a >> 24) & 0xFF_FFFF) as f32 * K,
        ((b >> 16) & 0xFF_FFFF) as f32 * K,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..1000 {
            let x = a.next_u64();
            assert_eq!(x, b.next_u64());
        }
        let mut r = Rng::new(7);
        for _ in 0..10_000 {
            let f = r.next_f32();
            assert!((0.0..1.0).contains(&f), "f32 out of range: {f}");
            let g = r.range(-2.5, 4.0);
            assert!((-2.5..4.0).contains(&g), "range out of range: {g}");
        }
    }

    #[test]
    fn different_seeds_diverge() {
        let mut a = Rng::new(1);
        let mut b = Rng::new(2);
        let mut same = 0;
        for _ in 0..64 {
            if a.next_u64() == b.next_u64() {
                same += 1;
            }
        }
        assert!(same < 2);
    }

    #[test]
    fn dither_hashes_are_pure_and_bounded() {
        for y in -5..5 {
            for x in -5..5 {
                let d = hash3_01(x, y, 99);
                assert!(d.iter().all(|v| (0.0..1.0).contains(v)));
                assert_eq!(d, hash3_01(x, y, 99));
                assert_ne!(d, hash3_01(x, y, 100));
                assert_ne!(hash3_01(x, y, 99), hash3_01(x + 1, y, 99));
            }
        }
    }
}
