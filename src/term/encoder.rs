//! Half-block cell encoding and ANSI diff rendering.
//!
//! One terminal cell covers two vertically stacked pixels:
//! `▀` paints the top pixel with the foreground colour and the bottom pixel
//! with the background colour. Equal pixels collapse to a full block `█`.
//!
//! The public API below is the contract used by the app and tests.

use std::io::Write as _;

use crate::frame::{Frame, Rgb};

/// Start of a synchronized update (DEC private mode 2026).
const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
/// End of a synchronized update.
const SYNC_END: &[u8] = b"\x1b[?2026l";

/// One terminal cell: a single-width glyph plus explicit 24-bit colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Glyph: `▀`, `█`, ` ` or any single-width overlay character.
    pub ch: char,
    /// Foreground colour (top pixel for `▀`).
    pub fg: Rgb,
    /// Background colour (bottom pixel for `▀`).
    pub bg: Rgb,
}

impl Cell {
    pub const fn new(ch: char, fg: Rgb, bg: Rgb) -> Self {
        Self { ch, fg, bg }
    }

    /// A glyph on a uniform background (text/overlay helper).
    pub const fn glyph(ch: char, fg: Rgb, bg: Rgb) -> Self {
        Self { ch, fg, bg }
    }

    /// An empty cell filled with `bg` (foreground = background).
    pub const fn blank(bg: Rgb) -> Self {
        Self {
            ch: ' ',
            fg: bg,
            bg,
        }
    }
}

/// Convert a pixel frame into half-block cells, row-major, `width` cells per
/// row and `ceil(height / 2)` cell rows.
///
/// * top pixel == bottom pixel → `█` with `fg = bg = colour`
/// * otherwise → `▀` with `fg = top`, `bg = bottom`
/// * odd pixel height: the missing bottom pixel is treated as black
pub fn frame_to_cells(frame: &Frame) -> Vec<Cell> {
    let width = frame.width() as usize;
    let height = frame.height() as usize;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let cell_rows = height.div_ceil(2);
    let mut cells = Vec::with_capacity(width * cell_rows);
    for r in 0..cell_rows {
        let top_y = 2 * r;
        let top_row = frame.row(top_y as u32);
        let bottom_row = if top_y + 1 < height {
            Some(frame.row((top_y + 1) as u32))
        } else {
            None
        };
        for x in 0..width {
            let top = top_row[x];
            let bottom = match bottom_row {
                Some(row) => row[x],
                None => Rgb::BLACK,
            };
            if top == bottom {
                cells.push(Cell::new('█', top, top));
            } else {
                cells.push(Cell::new('▀', top, bottom));
            }
        }
    }
    cells
}

/// Stateful diff encoder: remembers the previously displayed cell grid and
/// emits ANSI only for cells that changed.
///
/// Encoding a grid with no changes returns an empty `Vec`. Otherwise the
/// emitted bytes are wrapped in synchronized-update markers
/// (`ESC[?2026h` … `ESC[?2026l`), use 1-based cursor positions
/// (`ESC[row;colH`) and 24-bit SGR colours (`ESC[38;2;r;g;b;48;2;r;g;bm`,
/// emitting only the attributes that differ from the current pen, with the
/// pen reset to "unknown" at the start of each `encode` call).
pub struct DiffEncoder {
    cols: u16,
    rows: u16,
    prev: Vec<Cell>,
}

impl DiffEncoder {
    /// Create an encoder for a `cols × rows` cell grid; nothing is displayed
    /// yet, so the first encode is a full redraw.
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            prev: Vec::new(),
        }
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    /// Change the grid size and forget the previous image (forces full
    /// redraw on the next encode).
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.prev.clear();
    }

    /// Forget the previous image while keeping dimensions.
    pub fn reset(&mut self) {
        self.prev.clear();
    }

    /// Encode a complete `cols × rows` cell grid.
    ///
    /// # Panics
    /// Panics if `cells.len() != cols * rows`.
    pub fn encode(&mut self, cells: &[Cell]) -> Vec<u8> {
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let expected = cols * rows;
        assert_eq!(
            cells.len(),
            expected,
            "cell grid must contain cols * rows = {expected} cells, got {}",
            cells.len()
        );

        let full_redraw = self.prev.len() != expected;
        let any_change = if full_redraw {
            expected > 0
        } else {
            self.prev.iter().zip(cells.iter()).any(|(a, b)| a != b)
        };
        if !any_change {
            return Vec::new();
        }

        let mut out: Vec<u8> = Vec::with_capacity(64 + expected * 4);
        out.extend_from_slice(SYNC_BEGIN);

        // The pen is unknown when `encode` starts: the first emitted cell always
        // writes both foreground and background in one combined SGR sequence.
        let mut pen_fg: Option<Rgb> = None;
        let mut pen_bg: Option<Rgb> = None;
        let mut last_emitted: Option<(usize, usize)> = None;

        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let cell = cells[idx];
                if !full_redraw && self.prev[idx] == cell {
                    continue;
                }

                // Cursor moves are only needed when the target is not the cell
                // immediately to the right of the previously emitted cell.
                let adjacent = matches!(last_emitted, Some((pr, pc)) if pr == r && pc + 1 == c);
                if !adjacent {
                    let _ = write!(out, "\x1b[{};{}H", r + 1, c + 1);
                }

                let fg_changed = pen_fg != Some(cell.fg);
                let bg_changed = pen_bg != Some(cell.bg);
                match (fg_changed, bg_changed) {
                    (true, true) => {
                        let _ = write!(
                            out,
                            "\x1b[38;2;{};{};{};48;2;{};{};{}m",
                            cell.fg.r, cell.fg.g, cell.fg.b, cell.bg.r, cell.bg.g, cell.bg.b
                        );
                        pen_fg = Some(cell.fg);
                        pen_bg = Some(cell.bg);
                    }
                    (true, false) => {
                        let _ = write!(out, "\x1b[38;2;{};{};{}m", cell.fg.r, cell.fg.g, cell.fg.b);
                        pen_fg = Some(cell.fg);
                    }
                    (false, true) => {
                        let _ = write!(out, "\x1b[48;2;{};{};{}m", cell.bg.r, cell.bg.g, cell.bg.b);
                        pen_bg = Some(cell.bg);
                    }
                    (false, false) => {}
                }

                let mut glyph = [0u8; 4];
                out.extend_from_slice(cell.ch.encode_utf8(&mut glyph).as_bytes());
                last_emitted = Some((r, c));
            }
        }

        out.extend_from_slice(SYNC_END);

        self.prev.clear();
        self.prev.extend_from_slice(cells);
        out
    }

    /// Convert `frame` to cells (resizing if `frame.width()` or
    /// `ceil(frame.height()/2)` differs from the current grid) and encode.
    pub fn render(&mut self, frame: &Frame) -> Vec<u8> {
        let cols = frame.width().min(u16::MAX as u32) as u16;
        let rows = frame.height().div_ceil(2).min(u16::MAX as u32) as u16;
        if frame.width() == 0 || rows == 0 {
            self.resize(0, 0);
            return Vec::new();
        }
        if self.cols != cols || self.rows != rows {
            self.resize(cols, rows);
        }
        let cells = frame_to_cells(frame);
        let expected = cols as usize * rows as usize;
        if cells.len() == expected {
            return self.encode(&cells);
        }
        // Only reachable when the frame exceeds the u16 grid limits: crop to the
        // encodable `cols × rows` window instead of panicking inside `encode`.
        let cols_n = cols as usize;
        let rows_n = rows as usize;
        let stride = frame.width() as usize;
        let mut cropped = Vec::with_capacity(expected);
        for r in 0..rows_n {
            let start = r * stride;
            cropped.extend_from_slice(&cells[start..start + cols_n]);
        }
        self.encode(&cropped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb::new(255, 0, 0);
    const GREEN: Rgb = Rgb::new(0, 255, 0);
    const BLUE: Rgb = Rgb::new(0, 0, 255);
    const GREY: Rgb = Rgb::new(9, 9, 9);

    fn cell(ch: char, fg: Rgb, bg: Rgb) -> Cell {
        Cell::new(ch, fg, bg)
    }

    #[test]
    fn cell_helpers() {
        let c = Cell::new('▀', RED, BLUE);
        assert_eq!((c.ch, c.fg, c.bg), ('▀', RED, BLUE));
        let g = Cell::glyph('x', GREEN, BLUE);
        assert_eq!((g.ch, g.fg, g.bg), ('x', GREEN, BLUE));
        let b = Cell::blank(GREY);
        assert_eq!(b.ch, ' ');
        assert_eq!(b.fg, GREY);
        assert_eq!(b.bg, GREY);
    }

    #[test]
    fn frame_to_cells_maps_halves_and_uniform_pixels() {
        let mut frame = Frame::new(2, 2);
        frame.set_pixel(0, 0, RED);
        frame.set_pixel(0, 1, GREEN);
        frame.set_pixel(1, 0, GREY);
        frame.set_pixel(1, 1, GREY);
        let cells = frame_to_cells(&frame);
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0], cell('▀', RED, GREEN));
        assert_eq!(cells[1], cell('█', GREY, GREY));
    }

    #[test]
    fn frame_to_cells_row_major_and_multirow() {
        let mut frame = Frame::new(2, 4);
        for y in 0..4 {
            for x in 0..2 {
                frame.set_pixel(x, y, Rgb::new(x as u8, y as u8, 0));
            }
        }
        let cells = frame_to_cells(&frame);
        assert_eq!(cells.len(), 4);
        // row 0: pixels (0,0)= (0,0,0) / (0,1) = (0,1,0); (1,0)=(1,0,0)/(1,1)=(1,1,0)
        assert_eq!(cells[0], cell('▀', Rgb::new(0, 0, 0), Rgb::new(0, 1, 0)));
        assert_eq!(cells[1], cell('▀', Rgb::new(1, 0, 0), Rgb::new(1, 1, 0)));
        // row 1: y=2 / y=3
        assert_eq!(cells[2], cell('▀', Rgb::new(0, 2, 0), Rgb::new(0, 3, 0)));
        assert_eq!(cells[3], cell('▀', Rgb::new(1, 2, 0), Rgb::new(1, 3, 0)));
    }

    #[test]
    fn frame_to_cells_odd_height_pads_bottom_with_black() {
        let mut frame = Frame::new(2, 3);
        frame.set_pixel(0, 2, RED);
        frame.set_pixel(1, 2, Rgb::BLACK);
        let cells = frame_to_cells(&frame);
        assert_eq!(cells.len(), 4);
        // First cell row is fully black -> equal pixels collapse to █.
        assert_eq!(cells[0], cell('█', Rgb::BLACK, Rgb::BLACK));
        assert_eq!(cells[1], cell('█', Rgb::BLACK, Rgb::BLACK));
        // Second row: red over missing black -> ▀ with black background.
        assert_eq!(cells[2], cell('▀', RED, Rgb::BLACK));
        // Black over missing black -> █.
        assert_eq!(cells[3], cell('█', Rgb::BLACK, Rgb::BLACK));
    }

    #[test]
    fn frame_to_cells_single_pixel_frame() {
        let frame = Frame::new(1, 1);
        assert_eq!(
            frame_to_cells(&frame),
            vec![cell('█', Rgb::BLACK, Rgb::BLACK)]
        );
        let mut frame = Frame::new(1, 1);
        frame.set_pixel(0, 0, RED);
        assert_eq!(frame_to_cells(&frame), vec![cell('▀', RED, Rgb::BLACK)]);
    }

    #[test]
    fn frame_to_cells_zero_sized_frames_are_empty() {
        assert!(frame_to_cells(&Frame::new(0, 0)).is_empty());
        assert!(frame_to_cells(&Frame::new(4, 0)).is_empty());
        assert!(frame_to_cells(&Frame::new(0, 4)).is_empty());
    }

    #[test]
    fn first_encode_is_a_full_redraw_with_minimal_cursor_moves() {
        let cells = vec![
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
        ];
        let mut enc = DiffEncoder::new(2, 2);
        let out = enc.encode(&cells);
        let expected: Vec<u8> = [
            SYNC_BEGIN,
            b"\x1b[1;1H\x1b[38;2;255;0;0;48;2;255;0;0m",
            "█".as_bytes(),
            "█".as_bytes(),
            b"\x1b[2;1H",
            "█".as_bytes(),
            "█".as_bytes(),
            SYNC_END,
        ]
        .concat();
        assert_eq!(out, expected);
    }

    #[test]
    fn second_identical_encode_is_empty() {
        let cells = vec![cell('▀', RED, BLUE), cell('█', GREEN, GREEN)];
        let mut enc = DiffEncoder::new(2, 1);
        let first = enc.encode(&cells);
        assert!(!first.is_empty());
        assert!(enc.encode(&cells).is_empty());
        assert!(enc.encode(&cells).is_empty());
        assert_eq!(enc.cols(), 2);
        assert_eq!(enc.rows(), 1);
    }

    #[test]
    fn single_cell_diff_is_minimal() {
        let base = vec![
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
        ];
        let mut enc = DiffEncoder::new(2, 2);
        let _ = enc.encode(&base);

        let mut changed = base.clone();
        changed[3] = cell('▀', GREEN, RED);
        let out = enc.encode(&changed);
        let expected: Vec<u8> = [
            SYNC_BEGIN,
            b"\x1b[2;2H",
            b"\x1b[38;2;0;255;0;48;2;255;0;0m",
            "▀".as_bytes(),
            SYNC_END,
        ]
        .concat();
        assert_eq!(out, expected);

        // No trailing reset and no extra cursor movement.
        let s = String::from_utf8_lossy(&out).into_owned();
        assert!(!s.contains("\x1b[0m"));
        assert_eq!(out.windows(2).filter(|w| *w == b"\x1b[").count(), 4);
        // Encoding again with no changes yields nothing.
        assert!(enc.encode(&changed).is_empty());
    }

    #[test]
    fn adjacent_changed_cells_share_a_cursor_move_and_minimise_sgr() {
        let base = vec![
            cell('█', RED, BLUE),
            cell('█', RED, BLUE),
            cell('█', RED, BLUE),
            cell('█', RED, BLUE),
        ];
        let mut enc = DiffEncoder::new(2, 2);
        let _ = enc.encode(&base);

        // Change (0,0): new fg GREEN, new bg BLUE (only fg differs from new pen)
        // Change (0,1): same fg GREEN, new bg RED (only bg differs from pen)
        // Change (1,0): new fg BLUE, bg RED (only fg differs after cursor move)
        let mut changed = base.clone();
        changed[0] = cell('█', GREEN, BLUE);
        changed[1] = cell('█', GREEN, RED);
        changed[2] = cell('█', BLUE, RED);
        let out = enc.encode(&changed);
        let expected: Vec<u8> = [
            SYNC_BEGIN,
            // First changed cell: cursor move + combined fg/bg (pen unknown).
            b"\x1b[1;1H\x1b[38;2;0;255;0;48;2;0;0;255m",
            "█".as_bytes(),
            // (0,1) is adjacent: no cursor move, only background changes.
            b"\x1b[48;2;255;0;0m",
            "█".as_bytes(),
            // (1,0) wraps to a new row: cursor move, only foreground changes.
            b"\x1b[2;1H\x1b[38;2;0;0;255m",
            "█".as_bytes(),
            SYNC_END,
        ]
        .concat();
        assert_eq!(out, expected);
        // (1,1) is unchanged so it must not be emitted.
        assert_eq!(
            out.windows("█".len())
                .filter(|w| *w == "█".as_bytes())
                .count(),
            3
        );
    }

    #[test]
    fn pen_state_is_reset_between_encode_calls() {
        let base = vec![cell('█', RED, RED), cell('█', RED, RED)];
        let mut enc = DiffEncoder::new(2, 1);
        let _ = enc.encode(&base);
        let mut changed = base.clone();
        changed[1] = cell('█', RED, BLUE);
        let out = enc.encode(&changed);
        // Cursor move (not adjacent to anything emitted in this call) plus
        // combined SGR because the pen is unknown at the start of the call.
        assert_eq!(
            out,
            [
                SYNC_BEGIN,
                b"\x1b[1;2H\x1b[38;2;255;0;0;48;2;0;0;255m".as_slice(),
                "█".as_bytes(),
                SYNC_END,
            ]
            .concat()
        );
    }

    #[test]
    fn resize_and_reset_force_full_redraws() {
        let cells = vec![cell('█', RED, RED), cell('█', RED, RED)];
        let mut enc = DiffEncoder::new(2, 1);
        let first = enc.encode(&cells);
        assert!(enc.encode(&cells).is_empty());

        enc.reset();
        let after_reset = enc.encode(&cells);
        assert_eq!(after_reset, first);

        enc.resize(2, 1);
        assert_eq!(enc.cols(), 2);
        assert_eq!(enc.rows(), 1);
        let after_resize = enc.encode(&cells);
        assert_eq!(after_resize, first);

        enc.resize(2, 2);
        assert_eq!(enc.cols(), 2);
        assert_eq!(enc.rows(), 2);
        let other = vec![
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
            cell('█', RED, RED),
        ];
        let big = enc.encode(&other);
        assert!(big.starts_with(SYNC_BEGIN));
        assert!(big.ends_with(SYNC_END));
    }

    #[test]
    #[should_panic]
    fn encode_panics_on_wrong_cell_count() {
        let mut enc = DiffEncoder::new(2, 2);
        let _ = enc.encode(&[cell('█', RED, RED); 3]);
    }

    #[test]
    fn zero_sized_encoder_is_a_noop() {
        let mut enc = DiffEncoder::new(0, 0);
        assert!(enc.encode(&[]).is_empty());
        let one = vec![cell('█', RED, RED)];
        let mut enc = DiffEncoder::new(1, 1);
        let _ = enc.encode(&one);
        assert!(enc.encode(&one).is_empty());
    }

    #[test]
    fn render_resizes_when_frame_dimensions_change() {
        let mut enc = DiffEncoder::new(1, 1);
        let frame = Frame::new(3, 3);
        let out = enc.render(&frame);
        assert_eq!((enc.cols(), enc.rows()), (3, 2));
        assert!(out.starts_with(SYNC_BEGIN));
        assert!(!out.is_empty());
        assert!(
            enc.render(&frame).is_empty(),
            "same frame must emit nothing"
        );

        let mut other = Frame::new(3, 3);
        other.set_pixel(2, 2, RED);
        let delta = enc.render(&other);
        assert!(!delta.is_empty());
        assert!(enc.render(&other).is_empty());

        // Shrinking to a new size forces a full redraw with updated dims.
        let small = Frame::new(2, 2);
        let out = enc.render(&small);
        assert_eq!((enc.cols(), enc.rows()), (2, 1));
        let expected = DiffEncoder::new(2, 1).render(&small);
        assert_eq!(out, expected);
    }

    #[test]
    fn render_empty_frames_resets_dimensions_and_emits_nothing() {
        let mut enc = DiffEncoder::new(4, 2);
        let _ = enc.render(&Frame::new(4, 4));
        let out = enc.render(&Frame::new(0, 4));
        assert!(out.is_empty());
        assert_eq!((enc.cols(), enc.rows()), (0, 0));

        let _ = enc.render(&Frame::new(4, 4));
        let out = enc.render(&Frame::new(4, 0));
        assert!(out.is_empty());
        assert_eq!((enc.cols(), enc.rows()), (0, 0));

        let out = enc.render(&Frame::new(0, 0));
        assert!(out.is_empty());

        // Rendering a real frame afterwards is a full redraw again.
        let frame = Frame::new(2, 2);
        let out = enc.render(&frame);
        assert_eq!((enc.cols(), enc.rows()), (2, 1));
        assert!(!out.is_empty());
    }

    #[test]
    fn render_matches_encode_frame_to_cells() {
        let mut frame = Frame::new(3, 4);
        for (i, p) in frame.pixels_mut().iter_mut().enumerate() {
            *p = Rgb::new(i as u8, (i * 3) as u8, (i * 7) as u8);
        }
        let mut via_render = DiffEncoder::new(3, 2);
        let mut via_encode = DiffEncoder::new(3, 2);
        let a = via_render.render(&frame);
        let cells = frame_to_cells(&frame);
        let b = via_encode.encode(&cells);
        assert_eq!(a, b);
    }
}
