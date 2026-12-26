//! Independent aspect-ratio composition test for the twin crescent moons.
//!
//! The design direction is a clean, simple pair of red crescents anchored to
//! the horizontal centre of the frame and laid out in height units, so the
//! same pairing survives wide, reference, square and tall viewports. This test
//! works only on rendered RGB frames (not scene internals): it finds distinct
//! red crescent bodies in the sky, checks that they never touch/collide, that
//! their bounding boxes look crescent-like rather than discs or rings, and
//! that their centres follow the height-anchored layout.

use moonmeadow::{Frame, SceneParams, render};

/// Pixel dimensions (width x height in pixels) covering wide, reference,
/// square-ish and tall frames. Heights are even so they map cleanly to
/// terminal rows (rows = height / 2).
const SIZES: [(u32, u32); 6] = [
    (160, 90),
    (92, 92),
    (80, 140),
    (280, 130),
    (140, 140),
    (64, 160),
];

/// Height-anchored layout constants (fractions of frame height) from the
/// agreed composition: moon bounding-box centres sit at frame centre + these
/// offsets, and vertical centres at these fractions of the height.
const BIG_X_OFFSET_H: f32 = 0.010;
const SMALL_X_OFFSET_H: f32 = 0.126;
const BIG_Y_H: f32 = 0.205;
const SMALL_Y_H: f32 = 0.133;
/// Tolerance in pixels for thresholded/anti-aliased bounding-box centres.
const CENTER_TOLERANCE_PX: f32 = 2.5;

#[derive(Debug)]
struct MoonBody {
    pixels: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Debug)]
struct BBox {
    min_x: u32,
    max_x: u32,
    min_y: u32,
    max_y: u32,
}

impl MoonBody {
    fn bbox(&self) -> BBox {
        let mut min_x = u32::MAX;
        let mut max_x = 0;
        let mut min_y = u32::MAX;
        let mut max_y = 0;
        for &(x, y) in &self.pixels {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        BBox {
            min_x,
            max_x,
            min_y,
            max_y,
        }
    }

    fn area(&self) -> usize {
        self.pixels.len()
    }
}

impl BBox {
    fn width(&self) -> u32 {
        self.max_x - self.min_x + 1
    }

    fn height(&self) -> u32 {
        self.max_y - self.min_y + 1
    }

    /// Centre in continuous pixel coordinates (pixel `x` covers `[x, x+1]`).
    fn center(&self) -> (f32, f32) {
        (
            (self.min_x + self.max_x + 1) as f32 * 0.5,
            (self.min_y + self.max_y + 1) as f32 * 0.5,
        )
    }
}

/// Extract connected components (8-neighbour) of red moon-body pixels in the
/// upper sky band, ignoring tiny dither-level specks (<4 pixels). Components
/// are returned left-to-right.
fn upper_sky_moon_bodies(frame: &Frame) -> Vec<MoonBody> {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    let sky_rows = (h * 55 / 100).max(1);
    let mut mask = vec![false; w * h];
    for y in 0..sky_rows {
        for x in 0..w {
            let p = frame.pixel(x as u32, y as u32);
            // Bright saturated red body; green meadow and faint halo stay out.
            if p.r > 120 && p.g < 100 && p.r > p.g + 60 {
                mask[y * w + x] = true;
            }
        }
    }

    let mut seen = vec![false; w * h];
    let mut bodies = Vec::new();
    for y in 0..sky_rows {
        for x in 0..w {
            let start = y * w + x;
            if !mask[start] || seen[start] {
                continue;
            }
            let mut stack = vec![(x, y)];
            seen[start] = true;
            let mut pixels = Vec::new();
            while let Some((cx, cy)) = stack.pop() {
                pixels.push((cx as u32, cy as u32));
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = cx as isize + dx;
                        let ny = cy as isize + dy;
                        if nx < 0 || ny < 0 || nx >= w as isize || ny >= sky_rows as isize {
                            continue;
                        }
                        let ni = ny as usize * w + nx as usize;
                        if mask[ni] && !seen[ni] {
                            seen[ni] = true;
                            stack.push((nx as usize, ny as usize));
                        }
                    }
                }
            }
            if pixels.len() >= 4 {
                bodies.push(MoonBody { pixels });
            }
        }
    }
    bodies.sort_by_key(|body| body.bbox().min_x);
    bodies
}

#[test]
fn crescent_pair_is_aspect_invariant_distinct_and_clean() {
    for (w, h) in SIZES {
        let params = SceneParams {
            width: w,
            height: h,
            ..SceneParams::default()
        };
        let frame = render(8.0, 1337, &params);
        assert_eq!((frame.width(), frame.height()), (w, h));

        let bodies = upper_sky_moon_bodies(&frame);
        let summary: Vec<_> = bodies
            .iter()
            .map(|b| {
                let bb = b.bbox();
                (b.area(), bb.min_x, bb.max_x, bb.min_y, bb.max_y)
            })
            .collect();
        assert_eq!(
            bodies.len(),
            2,
            "{w}x{h}: expected exactly two separate red crescent bodies in the upper sky, got {summary:?}"
        );

        let big = &bodies[0];
        let small = &bodies[1];
        let bb = big.bbox();
        let sb = small.bbox();

        // Visible gap: at least one fully non-body column between the two
        // crescents, and clearly separate components.
        assert!(
            sb.min_x >= bb.max_x + 2,
            "{w}x{h}: crescents touch or collide: big cols {}..={}, small cols {}..={}",
            bb.min_x,
            bb.max_x,
            sb.min_x,
            sb.max_x
        );

        // Each body is substantial and crescent-like: an unfilled crescent
        // box has ~0.3-0.45 body coverage; a solid disc is ~0.7-0.8 and a
        // thin ring/sliver would fall outside the generous band too.
        for (label, body, bbox) in [("big", big, bb), ("small", small, sb)] {
            let area = body.area() as f32;
            let fill = area / (bbox.width() * bbox.height()) as f32;
            assert!(
                body.area() >= 10,
                "{w}x{h}: {label} crescent body too small ({} pixels)",
                body.area()
            );
            assert!(
                (0.20..0.65).contains(&fill),
                "{w}x{h}: {label} moon bbox fill ratio {fill:.3} (area {}, bbox {}x{}) is not crescent-like (solid disc or thin ring/sliver?)",
                body.area(),
                bbox.width(),
                bbox.height()
            );
        }

        // The pair is height-anchored around the frame's horizontal centre:
        // big crescent left of centre, small crescent right of it, both
        // vertically in the sky, independent of aspect ratio.
        let (big_cx, big_cy) = bb.center();
        let (small_cx, small_cy) = sb.center();
        let wf = w as f32;
        let hf = h as f32;
        let expected_big = (wf * 0.5 + BIG_X_OFFSET_H * hf, BIG_Y_H * hf);
        let expected_small = (wf * 0.5 + SMALL_X_OFFSET_H * hf, SMALL_Y_H * hf);

        assert!(
            (big_cx - expected_big.0).abs() <= CENTER_TOLERANCE_PX
                && (big_cy - expected_big.1).abs() <= CENTER_TOLERANCE_PX,
            "{w}x{h}: big crescent centre ({big_cx:.2},{big_cy:.2}) diverges from height-anchored expectation ({:.2},{:.2}) by more than {CENTER_TOLERANCE_PX} px",
            expected_big.0,
            expected_big.1
        );
        assert!(
            (small_cx - expected_small.0).abs() <= CENTER_TOLERANCE_PX
                && (small_cy - expected_small.1).abs() <= CENTER_TOLERANCE_PX,
            "{w}x{h}: small crescent centre ({small_cx:.2},{small_cy:.2}) diverges from height-anchored expectation ({:.2},{:.2}) by more than {CENTER_TOLERANCE_PX} px",
            expected_small.0,
            expected_small.1
        );
        assert!(
            small_cx - big_cx >= 0.10 * hf,
            "{w}x{h}: crescent horizontal separation {:.2} px is not height-proportional (expected ~0.116*H = {:.2} px)",
            small_cx - big_cx,
            0.116 * hf
        );
    }
}
