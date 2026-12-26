//! Half-block cell encoding and ANSI diff rendering.
//!
//! One terminal cell covers two vertically stacked pixels:
//! `▀` paints the top pixel with the foreground colour and the bottom pixel
//! with the background colour. Equal pixels collapse to a full block `█`.
//!
//! The public API below is the contract used by the app and tests.

use crate::frame::{Frame, Rgb};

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
    let _ = frame;
    todo!("terminal agent")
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
        let _ = cells;
        todo!("terminal agent")
    }

    /// Convert `frame` to cells (resizing if `frame.width()` or
    /// `ceil(frame.height()/2)` differs from the current grid) and encode.
    pub fn render(&mut self, frame: &Frame) -> Vec<u8> {
        let _ = frame;
        todo!("terminal agent")
    }
}
