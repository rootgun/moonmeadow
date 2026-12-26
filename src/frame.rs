//! RGB pixel framebuffer shared by the scene renderer and the terminal encoder.
//!
//! A [`Frame`] is a plain grid of 8-bit sRGB pixels. Terminal rendering treats
//! every pair of pixel rows as one terminal cell row (upper half block `▀`),
//! so a live frame has `width = columns` and `height = 2 * rows`.

/// One 8-bit sRGB pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
    pub const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };

    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    #[inline]
    pub const fn from_array(px: [u8; 3]) -> Self {
        Self {
            r: px[0],
            g: px[1],
            b: px[2],
        }
    }

    #[inline]
    pub const fn to_array(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }

    /// Integer luma approximation (Rec. 601, 0..=255).
    #[inline]
    pub const fn luma(self) -> u8 {
        ((self.r as u32 * 77 + self.g as u32 * 150 + self.b as u32 * 29) >> 8) as u8
    }

    #[inline]
    pub const fn is_black(self) -> bool {
        self.r == 0 && self.g == 0 && self.b == 0
    }
}

impl From<[u8; 3]> for Rgb {
    #[inline]
    fn from(px: [u8; 3]) -> Self {
        Self::from_array(px)
    }
}

impl From<Rgb> for [u8; 3] {
    #[inline]
    fn from(c: Rgb) -> Self {
        c.to_array()
    }
}

/// A row-major RGB8 framebuffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<Rgb>,
}

impl Frame {
    /// Allocate a black frame. Zero-sized frames are valid and empty.
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            pixels: vec![Rgb::BLACK; len],
        }
    }

    /// Build a frame from existing pixels.
    ///
    /// # Panics
    /// Panics if `pixels.len() != width * height`.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<Rgb>) -> Self {
        let expected = (width as usize).saturating_mul(height as usize);
        assert_eq!(
            pixels.len(),
            expected,
            "pixel buffer length must equal width * height"
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    #[inline]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }

    #[inline]
    pub fn pixel_count(&self) -> usize {
        self.pixels.len()
    }

    #[inline]
    pub fn pixels(&self) -> &[Rgb] {
        &self.pixels
    }

    #[inline]
    pub fn pixels_mut(&mut self) -> &mut [Rgb] {
        &mut self.pixels
    }

    /// Read a pixel. Out-of-bounds coordinates return [`Rgb::BLACK`].
    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> Rgb {
        if x >= self.width || y >= self.height {
            return Rgb::BLACK;
        }
        let idx = y as usize * self.width as usize + x as usize;
        self.pixels[idx]
    }

    /// Write a pixel. Out-of-bounds coordinates are ignored.
    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, color: Rgb) {
        if x < self.width && y < self.height {
            let idx = y as usize * self.width as usize + x as usize;
            self.pixels[idx] = color;
        }
    }

    /// Mutable pixel access, `None` when out of bounds.
    #[inline]
    pub fn get_mut(&mut self, x: u32, y: u32) -> Option<&mut Rgb> {
        if x < self.width && y < self.height {
            let idx = y as usize * self.width as usize + x as usize;
            Some(&mut self.pixels[idx])
        } else {
            None
        }
    }

    /// One pixel row; empty slice when `y` is out of bounds.
    #[inline]
    pub fn row(&self, y: u32) -> &[Rgb] {
        if y >= self.height {
            return &[];
        }
        let w = self.width as usize;
        &self.pixels[y as usize * w..(y as usize + 1) * w]
    }

    pub fn fill(&mut self, color: Rgb) {
        self.pixels.fill(color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_frame_is_black_and_sized() {
        let f = Frame::new(3, 2);
        assert_eq!(f.width(), 3);
        assert_eq!(f.height(), 2);
        assert_eq!(f.pixel_count(), 6);
        assert!(f.pixels().iter().all(|p| *p == Rgb::BLACK));
        assert!(!f.is_empty());
    }

    #[test]
    fn zero_sized_frame_is_valid() {
        let f = Frame::new(0, 10);
        assert!(f.is_empty());
        assert_eq!(f.pixel(0, 0), Rgb::BLACK);
        let f = Frame::new(10, 0);
        assert!(f.is_empty());
        assert_eq!(f.row(0), &[]);
    }

    #[test]
    fn get_set_and_bounds() {
        let mut f = Frame::new(4, 3);
        let c = Rgb::new(10, 20, 30);
        f.set_pixel(3, 2, c);
        assert_eq!(f.pixel(3, 2), c);
        assert_eq!(f.pixels()[2 * 4 + 3], c);
        assert_eq!(f.pixel(4, 2), Rgb::BLACK);
        assert_eq!(f.pixel(0, 3), Rgb::BLACK);
        f.set_pixel(9, 9, c); // ignored
        assert_eq!(f.row(2), &[Rgb::BLACK, Rgb::BLACK, Rgb::BLACK, c]);
        assert_eq!(f.row(3), &[]);
        *f.get_mut(0, 0).unwrap() = c;
        assert_eq!(f.pixel(0, 0), c);
        assert!(f.get_mut(4, 0).is_none());
    }

    #[test]
    fn rgb_conversions_and_luma() {
        assert_eq!(Rgb::from([1, 2, 3]).to_array(), [1, 2, 3]);
        assert_eq!(Rgb::BLACK.luma(), 0);
        assert_eq!(Rgb::WHITE.luma(), 255);
        assert_eq!(Rgb::new(0, 255, 0).luma(), 149);
        assert!(Rgb::BLACK.is_black());
        assert!(!Rgb::new(0, 1, 0).is_black());
    }

    #[test]
    #[should_panic]
    fn from_pixels_rejects_wrong_length() {
        let _ = Frame::from_pixels(2, 2, vec![Rgb::BLACK; 3]);
    }
}
