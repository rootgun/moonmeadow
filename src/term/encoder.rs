//! Half-block cell encoding and ANSI diff rendering.
//!
//! One terminal cell covers two vertically stacked pixels:
//! `▀` paints the top pixel with the foreground colour and the bottom pixel
//! with the background colour. Equal pixels collapse to a full block `█`.
//!
//! The public API below is the contract used by the app and tests.

use crate::frame::{Frame, Rgb};

/// Start of a synchronized update (DEC private mode 2026).
const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
/// End of a synchronized update.
const SYNC_END: &[u8] = b"\x1b[?2026l";
const GLYPH_TOP: [u8; 3] = [0xE2, 0x96, 0x80]; // '▀'
const GLYPH_FULL: [u8; 3] = [0xE2, 0x96, 0x88]; // '█'

/// Decimal pairs `00`..`99` for allocation-free integer formatting.
const DIGIT_PAIRS: [u8; 200] = {
    let mut table = [0u8; 200];
    let mut i = 0usize;
    while i < 100 {
        table[i * 2] = b'0' + (i / 10) as u8;
        table[i * 2 + 1] = b'0' + (i % 10) as u8;
        i += 1;
    }
    table
};

#[inline]
fn push_pair(out: &mut Vec<u8>, n: u16) {
    let idx = (n as usize) * 2;
    out.extend_from_slice(&DIGIT_PAIRS[idx..idx + 2]);
}

#[inline]
fn push_u8_dec(out: &mut Vec<u8>, n: u8) {
    if n < 10 {
        out.push(b'0' + n);
    } else if n < 100 {
        push_pair(out, n as u16);
    } else {
        out.push(b'0' + n / 100);
        push_pair(out, (n % 100) as u16);
    }
}

#[inline]
fn push_u16_dec(out: &mut Vec<u8>, n: u16) {
    if n < 100 {
        if n < 10 {
            out.push(b'0' + n as u8);
        } else {
            push_pair(out, n);
        }
    } else if n < 1_000 {
        out.push(b'0' + (n / 100) as u8);
        push_pair(out, n % 100);
    } else if n < 10_000 {
        out.push(b'0' + (n / 1_000) as u8);
        let r = n % 1_000;
        out.push(b'0' + (r / 100) as u8);
        push_pair(out, r % 100);
    } else {
        out.push(b'0' + (n / 10_000) as u8);
        let r = n % 10_000;
        out.push(b'0' + (r / 1_000) as u8);
        let r = r % 1_000;
        out.push(b'0' + (r / 100) as u8);
        push_pair(out, r % 100);
    }
}

#[inline]
fn push_rgb(out: &mut Vec<u8>, c: Rgb) {
    push_u8_dec(out, c.r);
    out.push(b';');
    push_u8_dec(out, c.g);
    out.push(b';');
    push_u8_dec(out, c.b);
}

#[inline]
fn push_glyph(out: &mut Vec<u8>, ch: char) {
    match ch {
        '▀' => out.extend_from_slice(&GLYPH_TOP),
        '█' => out.extend_from_slice(&GLYPH_FULL),
        c if c.is_ascii() => out.push(c as u8),
        c => {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
}

#[inline]
fn push_cursor(out: &mut Vec<u8>, row1: u16, col1: u16) {
    out.extend_from_slice(b"\x1b[");
    push_u16_dec(out, row1);
    out.push(b';');
    push_u16_dec(out, col1);
    out.push(b'H');
}

/// Emit cursor move (if needed), changed SGR attributes and the glyph for one
/// changed cell. `last_col` is the previously emitted column in the same row.
#[inline]
fn emit_cell(
    out: &mut Vec<u8>,
    pen_fg: &mut Option<Rgb>,
    pen_bg: &mut Option<Rgb>,
    last_col: &mut Option<usize>,
    row1: u16,
    col: usize,
    cell: Cell,
) {
    if !matches!(*last_col, Some(lc) if lc + 1 == col) {
        push_cursor(out, row1, col as u16 + 1);
    }
    let fg_changed = *pen_fg != Some(cell.fg);
    let bg_changed = *pen_bg != Some(cell.bg);
    if fg_changed && bg_changed {
        out.extend_from_slice(b"\x1b[38;2;");
        push_rgb(out, cell.fg);
        out.extend_from_slice(b";48;2;");
        push_rgb(out, cell.bg);
        out.push(b'm');
        *pen_fg = Some(cell.fg);
        *pen_bg = Some(cell.bg);
    } else if fg_changed {
        out.extend_from_slice(b"\x1b[38;2;");
        push_rgb(out, cell.fg);
        out.push(b'm');
        *pen_fg = Some(cell.fg);
    } else if bg_changed {
        out.extend_from_slice(b"\x1b[48;2;");
        push_rgb(out, cell.bg);
        out.push(b'm');
        *pen_bg = Some(cell.bg);
    }
    push_glyph(out, cell.ch);
    *last_col = Some(col);
}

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
    let mut cells = Vec::new();
    frame_to_cells_into(frame, &mut cells);
    cells
}

/// Convert `frame` into `out`, reusing its allocation (cleared first).
///
/// Produces exactly the same cells as [`frame_to_cells`]; this variant avoids
/// allocating a fresh cell grid on every live frame.
pub fn frame_to_cells_into(frame: &Frame, out: &mut Vec<Cell>) {
    let width = frame.width() as usize;
    let height = frame.height() as usize;
    out.clear();
    if width == 0 || height == 0 {
        return;
    }
    let cell_rows = height.div_ceil(2);
    out.reserve(width * cell_rows);
    let pixels = frame.pixels();
    for r in 0..cell_rows {
        let top_y = 2 * r;
        let top = &pixels[top_y * width..(top_y + 1) * width];
        let bottom_start = (top_y + 1) * width;
        if bottom_start + width <= pixels.len() {
            let bottom = &pixels[bottom_start..bottom_start + width];
            for (&t, &b) in top.iter().zip(bottom.iter()) {
                out.push(if t == b {
                    Cell::new('█', t, t)
                } else {
                    Cell::new('▀', t, b)
                });
            }
        } else {
            // Odd pixel height: the missing bottom pixel is black.
            for &t in top {
                out.push(if t == Rgb::BLACK {
                    Cell::new('█', t, t)
                } else {
                    Cell::new('▀', t, Rgb::BLACK)
                });
            }
        }
    }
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

    #[inline]
    fn assert_grid(&self, cells: &[Cell]) {
        let expected = self.cols as usize * self.rows as usize;
        assert_eq!(
            cells.len(),
            expected,
            "cell grid must contain cols * rows = {expected} cells, got {}",
            cells.len()
        );
    }

    #[inline]
    fn reserve_out(&self, out: &mut Vec<u8>) {
        let expected = self.cols as usize * self.rows as usize;
        // Steady-state live frames need roughly 10 bytes per cell at most
        // common sizes; reserve once here so frame encoding never reallocates.
        let want = 128usize.saturating_add(expected.saturating_mul(12));
        out.clear();
        if out.capacity() < want {
            out.reserve(want);
        }
    }

    /// Core single-pass diff encoder: clears `out`, writes the synchronized
    /// update if any cell changed, and returns whether anything was emitted.
    /// Does not touch `self.prev`.
    fn encode_core(&self, cells: &[Cell], out: &mut Vec<u8>) -> bool {
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let expected = cols * rows;
        out.clear();
        if expected == 0 {
            return false;
        }
        let full_redraw = self.prev.len() != expected;
        let prev = self.prev.as_slice();
        out.extend_from_slice(SYNC_BEGIN);

        // The pen is unknown when encoding starts: the first emitted cell writes
        // both foreground and background in one combined SGR sequence.
        let mut pen_fg: Option<Rgb> = None;
        let mut pen_bg: Option<Rgb> = None;
        let mut any = false;

        for r in 0..rows {
            let start = r * cols;
            let row = &cells[start..start + cols];
            let row1 = (r + 1) as u16;
            // `last_col` only tracks adjacency inside the current row, so a
            // row wrap always emits a cursor move.
            let mut last_col: Option<usize> = None;
            if full_redraw {
                for (c, &cell) in row.iter().enumerate() {
                    emit_cell(out, &mut pen_fg, &mut pen_bg, &mut last_col, row1, c, cell);
                }
                any = true;
            } else {
                let prev_row = &prev[start..start + cols];
                for (c, (&cell, &old)) in row.iter().zip(prev_row.iter()).enumerate() {
                    if cell == old {
                        continue;
                    }
                    emit_cell(out, &mut pen_fg, &mut pen_bg, &mut last_col, row1, c, cell);
                    any = true;
                }
            }
        }

        if !any {
            out.clear();
            return false;
        }
        out.extend_from_slice(SYNC_END);
        true
    }

    #[inline]
    fn commit_prev(&mut self, cells: &[Cell]) {
        if self.prev.len() == cells.len() {
            self.prev.copy_from_slice(cells);
        } else {
            self.prev.clear();
            self.prev.extend_from_slice(cells);
        }
    }

    /// Encode a complete `cols × rows` cell grid.
    ///
    /// # Panics
    /// Panics if `cells.len() != cols * rows`.
    pub fn encode(&mut self, cells: &[Cell]) -> Vec<u8> {
        self.assert_grid(cells);
        let expected = cells.len();
        if expected == 0 {
            return Vec::new();
        }
        if self.prev.len() == expected && self.prev.as_slice() == cells {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(64 + expected * 4);
        let changed = self.encode_core(cells, &mut out);
        if changed {
            self.commit_prev(cells);
        }
        out
    }

    /// Encode a grid into a caller-owned byte buffer, reusing its allocation
    /// (`out` is cleared first). Returns `true` when bytes were emitted and
    /// updates the remembered previous grid.
    ///
    /// # Panics
    /// Panics if `cells.len() != cols * rows`.
    pub fn encode_into(&mut self, cells: &[Cell], out: &mut Vec<u8>) -> bool {
        self.assert_grid(cells);
        self.reserve_out(out);
        let changed = self.encode_core(cells, out);
        if changed {
            self.commit_prev(cells);
        }
        changed
    }

    /// Encode a grid that is also the caller's scratch buffer: after encoding,
    /// `self.prev` and `cells` are swapped instead of copying the whole grid.
    /// On return `cells` holds the previous image (possibly empty after a
    /// resize) and must be overwritten before the next call.
    ///
    /// # Panics
    /// Panics if `cells.len() != cols * rows`.
    pub fn encode_swap(&mut self, cells: &mut Vec<Cell>, out: &mut Vec<u8>) -> bool {
        self.assert_grid(cells);
        self.reserve_out(out);
        let changed = self.encode_core(cells.as_slice(), out);
        std::mem::swap(&mut self.prev, cells);
        changed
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

    #[test]
    fn frame_to_cells_into_matches_and_reuses_buffer() {
        let mut frames = vec![
            Frame::new(0, 0),
            Frame::new(0, 4),
            Frame::new(4, 0),
            Frame::new(1, 1),
            Frame::new(2, 2),
            Frame::new(3, 3),
            Frame::new(7, 5),
        ];
        let mut pattern = Frame::new(5, 4);
        for (i, p) in pattern.pixels_mut().iter_mut().enumerate() {
            *p = Rgb::new(i as u8, (i * 5) as u8, (i * 11) as u8);
        }
        frames.push(pattern);

        let mut buf = Vec::new();
        for frame in &frames {
            let expected = frame_to_cells(frame);
            frame_to_cells_into(frame, &mut buf);
            assert_eq!(
                buf,
                expected,
                "mismatch for {}x{}",
                frame.width(),
                frame.height()
            );
        }
        // Reusing the buffer must not allocate again once it has grown.
        let cap = buf.capacity();
        let frame = frames.last().unwrap();
        let expected = frame_to_cells(frame);
        for _ in 0..5 {
            frame_to_cells_into(frame, &mut buf);
            assert_eq!(buf, expected);
            assert_eq!(buf.capacity(), cap, "buffer capacity must stay stable");
        }
        // Zero-sized frames clear the buffer without touching capacity.
        frame_to_cells_into(&Frame::new(0, 0), &mut buf);
        assert!(buf.is_empty());
        assert!(buf.capacity() >= cap);
    }

    #[test]
    fn encode_into_matches_encode_and_reuses_capacity() {
        let cols = 6usize;
        let rows = 3usize;
        let mut a = DiffEncoder::new(cols as u16, rows as u16);
        let mut b = DiffEncoder::new(cols as u16, rows as u16);
        let mut cells = vec![Cell::new('▀', RED, BLUE); cols * rows];
        let mut out = Vec::new();

        // Full redraw.
        assert!(a.encode_into(&cells, &mut out));
        assert_eq!(out, b.encode(&cells));
        assert!(!out.is_empty());

        // Incremental change: only one cell differs.
        cells[7] = Cell::new('█', GREEN, GREEN);
        assert!(a.encode_into(&cells, &mut out));
        assert_eq!(out, b.encode(&cells));

        // No-op frames return false, clear the buffer and keep capacity.
        for _ in 0..4 {
            out.extend_from_slice(b"stale");
            assert!(!a.encode_into(&cells, &mut out));
            assert!(out.is_empty());
        }
        let settled = out.capacity();
        cells[0] = Cell::new('█', BLUE, BLUE);
        assert!(a.encode_into(&cells, &mut out));
        assert_eq!(
            out.capacity(),
            settled,
            "capacity must be reused across frames"
        );
        assert_eq!(out, b.encode(&cells));
    }

    #[test]
    fn encode_swap_matches_encode_and_swaps_previous_grid() {
        let cols = 4usize;
        let rows = 2usize;
        let mut swap_enc = DiffEncoder::new(cols as u16, rows as u16);
        let mut ref_enc = DiffEncoder::new(cols as u16, rows as u16);
        let mut out = Vec::new();

        // Frame 1: uniform red; the first swap leaves the old empty prev grid.
        let grid1 = vec![Cell::new('█', RED, RED); cols * rows];
        let mut cells = grid1.clone();
        assert!(swap_enc.encode_swap(&mut cells, &mut out));
        assert_eq!(out, ref_enc.encode(&grid1));
        assert!(
            cells.is_empty(),
            "first swap leaves the old empty prev grid"
        );
        assert!(out.starts_with(SYNC_BEGIN) && out.ends_with(SYNC_END));

        // Frame 2: one cell changes; afterwards `cells` holds frame 1's grid.
        let mut grid2 = grid1.clone();
        grid2[5] = Cell::new('▀', GREEN, BLUE);
        cells = grid2.clone();
        assert!(swap_enc.encode_swap(&mut cells, &mut out));
        assert_eq!(out, ref_enc.encode(&grid2));
        assert_eq!(cells, grid1, "cells now holds the previous grid");

        // Frame 3 identical to frame 2: nothing emitted, output cleared.
        cells = grid2.clone();
        out.extend_from_slice(b"stale");
        assert!(!swap_enc.encode_swap(&mut cells, &mut out));
        assert!(out.is_empty());
        assert!(ref_enc.encode(&grid2).is_empty());

        // Frame 4: another diff, reusing the byte buffer capacity.
        let mut grid4 = grid2.clone();
        grid4[0] = Cell::new('█', BLUE, BLUE);
        cells = grid4.clone();
        let cap = out.capacity();
        assert!(swap_enc.encode_swap(&mut cells, &mut out));
        assert_eq!(out, ref_enc.encode(&grid4));
        assert!(out.capacity() >= cap);
    }

    #[test]
    fn encode_swap_and_encode_into_panic_on_wrong_length() {
        let mut enc = DiffEncoder::new(2, 1);
        let mut out = Vec::new();
        let mut bad = vec![Cell::blank(Rgb::BLACK); 1];
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            enc.encode_swap(&mut bad, &mut out)
        }));
        assert!(r.is_err());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            enc.encode_into(&bad, &mut out)
        }));
        assert!(r.is_err());
    }

    #[test]
    fn decimal_and_glyph_helpers_match_std_formatting() {
        for n in [
            0u16, 1, 7, 9, 10, 11, 99, 100, 101, 199, 255, 999, 1000, 1001, 5432, 9999, 10_000,
            10_001, 65_535,
        ] {
            let mut out = Vec::new();
            push_u16_dec(&mut out, n);
            assert_eq!(String::from_utf8(out).unwrap(), n.to_string(), "n={n}");
        }
        for n in 0..=255u8 {
            let mut out = Vec::new();
            push_u8_dec(&mut out, n);
            assert_eq!(String::from_utf8(out).unwrap(), n.to_string(), "n={n}");
        }
        for ch in ['▀', '█', ' ', 'A', '·', '┌', '░', '▓', '═', 'é'] {
            let mut out = Vec::new();
            push_glyph(&mut out, ch);
            let mut expected = [0u8; 4];
            assert_eq!(out, ch.encode_utf8(&mut expected).as_bytes(), "ch={ch:?}");
        }
    }

    #[test]
    fn large_cursor_coordinates_format_correctly() {
        // 120 columns -> cursor column 120 exercises three-digit formatting.
        let cols = 120usize;
        let rows = 2usize;
        let blank = vec![Cell::new('█', RED, RED); cols * rows];
        let mut enc = DiffEncoder::new(cols as u16, rows as u16);
        let _ = enc.encode(&blank);
        let mut changed = blank.clone();
        changed[cols + cols - 1] = Cell::new('▀', GREEN, BLUE);
        let out = enc.encode(&changed);
        let expected: Vec<u8> = [
            SYNC_BEGIN,
            b"\x1b[2;120H\x1b[38;2;0;255;0;48;2;0;0;255m".as_slice(),
            "▀".as_bytes(),
            SYNC_END,
        ]
        .concat();
        assert_eq!(out, expected);
    }
}
