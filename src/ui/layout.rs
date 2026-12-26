//! Shared palette and pure layout/painting primitives for the overlays.
//!
//! Everything here works on a plain `&mut [Cell]` grid of `cols × rows` cells;
//! there is no terminal I/O. All painters clip against the grid bounds so tiny
//! viewports (even 1×1) never panic.

use std::fmt::Write as _;

use crate::frame::Rgb;
use crate::term::Cell;

/// Dark green-black panel background (#07110c).
pub const PANEL_BG: Rgb = Rgb::new(0x07, 0x11, 0x0c);
/// Accent lime (#b6ff6a).
pub const ACCENT: Rgb = Rgb::new(0xb6, 0xff, 0x6a);
/// Red accent (#ff4b3e) for the paused badge and errors.
pub const RED: Rgb = Rgb::new(0xff, 0x4b, 0x3e);
/// Dim green-grey labels (#7f9b86).
pub const LABEL: Rgb = Rgb::new(0x7f, 0x9b, 0x86);
/// Bright value text (#e8ffd9).
pub const VALUE: Rgb = Rgb::new(0xe8, 0xff, 0xd9);
/// Selected row background (#143222).
pub const SEL_BG: Rgb = Rgb::new(0x14, 0x32, 0x22);
/// Panel border (#2a4c3c).
pub const BORDER: Rgb = Rgb::new(0x2a, 0x4c, 0x3c);
/// Filled slider cells on unselected rows: a calm muted mid-green (#559450).
/// The bright [`ACCENT`] lime is reserved for the selected row's fill.
pub const SLIDER_FILL: Rgb = Rgb::new(0x55, 0x94, 0x50);
/// Empty slider blocks (#2b4a3a).
pub const TRACK: Rgb = Rgb::new(0x2b, 0x4a, 0x3a);
/// Footer hints / separators (#5c7a68).
pub const DIM: Rgb = Rgb::new(0x5c, 0x7a, 0x68);

/// Small stack buffer for allocation-free formatting through
/// [`std::fmt::Write`], used on the per-frame overlay hot path.
pub struct FmtBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> FmtBuf<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Borrow the formatted text (empty if a write overflowed the buffer).
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> Default for FmtBuf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> std::fmt::Write for FmtBuf<N> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let bytes = s.as_bytes();
        let end = self.len + bytes.len();
        if end > N {
            return Err(std::fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

/// A rectangle in cell coordinates (`right`/`bottom` are exclusive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> u16 {
        self.x.saturating_add(self.w)
    }

    pub const fn bottom(&self) -> u16 {
        self.y.saturating_add(self.h)
    }

    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

/// A `want_w × want_h` panel centred in the viewport, shrunk to fit and
/// clipped at the viewport edges when the terminal is smaller.
pub fn centered_rect(cols: u16, rows: u16, want_w: u16, want_h: u16) -> Rect {
    let w = want_w.min(cols);
    let h = want_h.min(rows);
    Rect {
        x: (cols - w) / 2,
        y: (rows - h) / 2,
        w,
        h,
    }
}

/// Write one cell if `(x, y)` is inside the viewport and the cell buffer.
pub fn put(cells: &mut [Cell], cols: u16, rows: u16, x: u16, y: u16, cell: Cell) {
    if x >= cols || y >= rows {
        return;
    }
    let idx = y as usize * cols as usize + x as usize;
    if let Some(slot) = cells.get_mut(idx) {
        *slot = cell;
    }
}

/// Fill `rect` with `cell`, clipped to `cols × rows`.
pub fn fill_rect(cells: &mut [Cell], cols: u16, rows: u16, rect: Rect, cell: Cell) {
    let cols_us = cols as usize;
    if cols_us == 0 {
        return;
    }
    let x0 = rect.x.min(cols) as usize;
    let x1 = rect.right().min(cols) as usize;
    let y0 = rect.y.min(rows) as usize;
    let y1 = rect.bottom().min(rows) as usize;
    if x0 >= x1 {
        return;
    }
    for y in y0..y1 {
        let start = y * cols_us;
        if start >= cells.len() {
            break;
        }
        let end = (start + cols_us).min(cells.len());
        let row = &mut cells[start..end];
        let stop = x1.min(row.len());
        if x0 < stop {
            row[x0..stop].fill(cell);
        }
    }
}

/// A clipped, single-row text painter. Each glyph advances exactly one column;
/// only single-width glyphs are ever passed to it.
pub struct RowPainter<'a> {
    /// The addressed row, truncated to the painter's right limit.
    row: &'a mut [Cell],
    x: u16,
    limit: u16,
}

impl<'a> RowPainter<'a> {
    /// Create a painter on row `y` covering columns `x..limit` (clipped to the
    /// grid width).
    pub fn new(cells: &'a mut [Cell], cols: u16, y: u16, x: u16, limit: u16) -> Self {
        let cols_us = cols as usize;
        let limit = limit.min(cols);
        let start = (y as usize).saturating_mul(cols_us).min(cells.len());
        let avail = (cells.len() - start).min(cols_us);
        let row = &mut cells[start..start + avail];
        let limit = limit.min(avail as u16);
        Self {
            row: &mut row[..limit as usize],
            x: x.min(limit),
            limit,
        }
    }

    /// Current cursor column.
    pub fn x(&self) -> u16 {
        self.x
    }

    /// Columns left before the painter's right limit.
    pub fn remaining(&self) -> u16 {
        self.limit.saturating_sub(self.x)
    }

    /// Move the cursor to `x` (clamped into `0..=limit`).
    pub fn set_x(&mut self, x: u16) {
        self.x = x.min(self.limit);
    }

    /// Emit one cell and advance.
    #[inline]
    pub fn put(&mut self, cell: Cell) {
        if self.x < self.limit {
            self.row[self.x as usize] = cell;
            self.x += 1;
        }
    }

    /// Write `text` (one column per `char`) clipped to the right limit.
    pub fn write(&mut self, text: &str, fg: Rgb, bg: Rgb) {
        let mut x = self.x as usize;
        for ch in text.chars() {
            if x >= self.row.len() {
                break;
            }
            self.row[x] = Cell::glyph(ch, fg, bg);
            x += 1;
        }
        self.x = x as u16;
    }

    /// Write `count` copies of `ch`, clipped to the right limit.
    pub fn fill(&mut self, count: u16, ch: char, fg: Rgb, bg: Rgb) {
        let start = self.x as usize;
        let end = (start + count as usize).min(self.row.len());
        if start < end {
            self.row[start..end].fill(Cell::glyph(ch, fg, bg));
            self.x = end as u16;
        }
    }

    /// Write `count` blank cells filled with `bg`.
    pub fn blank(&mut self, count: u16, bg: Rgb) {
        self.fill(count, ' ', bg, bg);
    }

    /// Fill the rest of the row up to the right limit with `ch`.
    pub fn fill_remaining(&mut self, ch: char, fg: Rgb, bg: Rgb) {
        let n = self.remaining();
        self.fill(n, ch, fg, bg);
    }
}

/// Draw the panel background, box border and title on the top border:
/// `┌─ moonmeadow · settings ─────┐`.
pub fn draw_panel_frame(
    cells: &mut [Cell],
    cols: u16,
    rows: u16,
    rect: Rect,
    title: &str,
    subtitle: &str,
) {
    if rect.is_empty() || cols == 0 || rows == 0 {
        return;
    }
    fill_rect(cells, cols, rows, rect, Cell::blank(PANEL_BG));
    if rect.w < 2 || rect.h < 2 {
        return;
    }
    let right = rect.right() - 1;
    let bottom = rect.bottom() - 1;

    {
        let mut top = RowPainter::new(cells, cols, rect.y, rect.x + 1, right);
        top.fill_remaining('─', BORDER, PANEL_BG);
    }
    {
        let mut bot = RowPainter::new(cells, cols, bottom, rect.x + 1, right);
        bot.fill_remaining('─', BORDER, PANEL_BG);
    }
    for y in (rect.y + 1)..bottom {
        put(
            cells,
            cols,
            rows,
            rect.x,
            y,
            Cell::glyph('│', BORDER, PANEL_BG),
        );
        put(
            cells,
            cols,
            rows,
            right,
            y,
            Cell::glyph('│', BORDER, PANEL_BG),
        );
    }
    put(
        cells,
        cols,
        rows,
        rect.x,
        rect.y,
        Cell::glyph('┌', BORDER, PANEL_BG),
    );
    put(
        cells,
        cols,
        rows,
        right,
        rect.y,
        Cell::glyph('┐', BORDER, PANEL_BG),
    );
    put(
        cells,
        cols,
        rows,
        rect.x,
        bottom,
        Cell::glyph('└', BORDER, PANEL_BG),
    );
    put(
        cells,
        cols,
        rows,
        right,
        bottom,
        Cell::glyph('┘', BORDER, PANEL_BG),
    );

    if rect.w >= 6 {
        // The top border is already filled with `─`; overwrite the middle with
        // " moonmeadow · settings " and keep dashes on either side.
        let mut p = RowPainter::new(cells, cols, rect.y, rect.x + 2, right);
        p.write(" ", PANEL_BG, PANEL_BG);
        p.write(title, ACCENT, PANEL_BG);
        p.write(" ", PANEL_BG, PANEL_BG);
        let sub_len = subtitle.chars().count() as u16;
        if p.remaining() >= sub_len + 3 {
            p.write("· ", LABEL, PANEL_BG);
            p.write(subtitle, LABEL, PANEL_BG);
            p.write(" ", BORDER, PANEL_BG);
        }
    }
}

/// First row index of a scroll window of `visible` rows that keeps `selected`
/// in view (minimal scrolling, clamped to the list).
pub fn scroll_window(total: usize, visible: usize, selected: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    let selected = selected.min(total - 1);
    selected.saturating_sub(visible - 1).min(total - visible)
}

/// Number of filled slider cells for `value` in `range` across `width` cells.
pub fn slider_filled(value: f32, range: (f32, f32), width: u16) -> u16 {
    if width == 0 {
        return 0;
    }
    let (lo, hi) = range;
    let span = hi - lo;
    let frac = if value.is_finite() && span > 0.0 {
        ((value - lo) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (frac * width as f32).round() as u32;
    filled.min(width as u32) as u16
}

/// Format a slider value into a stack buffer with two decimals; `signed`
/// prefixes a `+` for non-negative values (`wind_bias`).
pub fn format_value_into(value: f32, signed: bool, buf: &mut FmtBuf<16>) -> &str {
    // Normalise -0.0 so it never prints as "-0.00".
    let value = if value == 0.0 { 0.0 } else { value };
    buf.clear();
    let _ = if signed {
        write!(buf, "{value:+.2}")
    } else {
        write!(buf, "{value:.2}")
    };
    buf.as_str()
}

/// Format a slider value with two decimals; `signed` prefixes a `+` for
/// non-negative values (`wind_bias`).
pub fn format_value(value: f32, signed: bool) -> String {
    let mut buf = FmtBuf::<16>::new();
    format_value_into(value, signed, &mut buf).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cols: u16, rows: u16) -> Vec<Cell> {
        vec![Cell::blank(Rgb::BLACK); cols as usize * rows as usize]
    }

    fn row_text(cells: &[Cell], cols: u16, y: u16) -> String {
        (0..cols)
            .map(|x| cells[y as usize * cols as usize + x as usize].ch)
            .collect()
    }

    #[test]
    fn centered_rect_centers_and_shrinks() {
        assert_eq!(centered_rect(80, 24, 64, 17), Rect::new(8, 3, 64, 17));
        assert_eq!(centered_rect(100, 30, 64, 16), Rect::new(18, 7, 64, 16));
        assert_eq!(centered_rect(20, 5, 64, 17), Rect::new(0, 0, 20, 5));
        assert_eq!(centered_rect(1, 1, 64, 17), Rect::new(0, 0, 1, 1));
        assert_eq!(centered_rect(0, 0, 64, 17), Rect::new(0, 0, 0, 0));
        let r = centered_rect(65, 20, 64, 17);
        assert!(r.x + r.w <= 65 && r.y + r.h <= 20);
    }

    #[test]
    fn rect_helpers_are_saturating() {
        let r = Rect::new(10, 5, 4, 3);
        assert_eq!(r.right(), 14);
        assert_eq!(r.bottom(), 8);
        assert!(!r.is_empty());
        let huge = Rect::new(u16::MAX - 1, 0, 10, 0);
        assert_eq!(huge.right(), u16::MAX);
        assert!(huge.is_empty());
    }

    #[test]
    fn row_painter_clips_and_steps_one_column_per_char() {
        let (cols, rows) = (6u16, 2u16);
        let mut cells = grid(cols, rows);
        {
            let mut p = RowPainter::new(&mut cells, cols, 1, 2, 5);
            assert_eq!(p.remaining(), 3);
            p.write("abcdef", ACCENT, PANEL_BG);
            assert_eq!(p.x(), 5);
            p.write("z", RED, PANEL_BG);
            assert_eq!(p.x(), 5);
            assert_eq!(p.remaining(), 0);
        }
        assert_eq!(row_text(&cells, cols, 1), "  abc ");
        let c = cells[cols as usize + 2];
        assert_eq!(c.ch, 'a');
        assert_eq!(c.fg, ACCENT);
        assert_eq!(c.bg, PANEL_BG);
        // Untouched cells outside the painter remain black blanks.
        assert_eq!(cells[0], Cell::blank(Rgb::BLACK));
    }

    #[test]
    fn row_painter_on_tiny_grid_never_panics() {
        let mut cells = grid(1, 1);
        let mut p = RowPainter::new(&mut cells, 1, 0, 0, 10);
        p.write("moonmeadow", ACCENT, PANEL_BG);
        assert_eq!(p.x(), 1);
        assert_eq!(row_text(&cells, 1, 0), "m");
        // A buffer shorter than cols*rows is still handled gracefully.
        let mut short = vec![Cell::blank(Rgb::BLACK); 1];
        let mut p = RowPainter::new(&mut short, 5, 1, 0, 5);
        p.write("hello", ACCENT, PANEL_BG);
    }

    #[test]
    fn panel_frame_draws_box_title_and_clips() {
        let cols = 40;
        let rows = 8;
        let mut cells = grid(cols, rows);
        let rect = Rect::new(2, 1, 36, 6);
        draw_panel_frame(&mut cells, cols, rows, rect, "moonmeadow", "settings");
        let top = row_text(&cells, cols, 1);
        let bottom = row_text(&cells, cols, 6);
        assert!(top.starts_with("  ┌─ moonmeadow · settings "));
        assert_eq!(top.chars().nth(37), Some('┐'));
        assert_eq!(top.chars().nth(38), Some(' '));
        assert_eq!(bottom.chars().nth(2), Some('└'));
        assert_eq!(bottom.chars().nth(37), Some('┘'));
        assert_eq!(row_text(&cells, cols, 2).chars().nth(2), Some('│'));
        assert_eq!(row_text(&cells, cols, 2).chars().nth(37), Some('│'));
        // Background was filled.
        assert_eq!(cells[2 * cols as usize + 5].bg, PANEL_BG);
    }

    #[test]
    fn panel_frame_degenerate_and_narrow_sizes_never_panic() {
        // Every tiny viewport must be safe.
        for cols in 0..=4u16 {
            for rows in 0..=4u16 {
                let mut cells = grid(cols, rows);
                let rect = centered_rect(cols, rows, 64, 17);
                draw_panel_frame(&mut cells, cols, rows, rect, "moonmeadow", "help");
            }
        }
        // Narrow rect: title is truncated but corners survive.
        let (cols, rows) = (10u16, 3u16);
        let mut cells = grid(cols, rows);
        draw_panel_frame(
            &mut cells,
            cols,
            rows,
            Rect::new(0, 0, 10, 3),
            "moonmeadow",
            "help",
        );
        let top = row_text(&cells, cols, 0);
        assert!(top.starts_with('┌'));
        assert!(top.ends_with('┐'));
        assert!(
            !top.contains("help"),
            "subtitle should be dropped when it cannot fit: {top}"
        );
    }

    #[test]
    fn text_draw_helpers_fill_exactly() {
        let (cols, rows) = (8u16, 1u16);
        let mut cells = grid(cols, rows);
        let mut p = RowPainter::new(&mut cells, cols, 0, 0, cols);
        p.blank(2, SEL_BG);
        p.write("ab", VALUE, SEL_BG);
        p.fill(2, '░', TRACK, PANEL_BG);
        p.fill_remaining('─', BORDER, PANEL_BG);
        assert_eq!(row_text(&cells, cols, 0), "  ab░░──");
        assert_eq!(cells[0], Cell::blank(SEL_BG));
        assert_eq!(cells[2].fg, VALUE);
        assert_eq!(cells[4].fg, TRACK);
        assert_eq!(cells[5].fg, TRACK);
        assert_eq!(cells[6].ch, '─');
    }

    #[test]
    fn scroll_window_keeps_selection_visible() {
        assert_eq!(scroll_window(13, 13, 0), 0);
        assert_eq!(scroll_window(13, 13, 12), 0);
        assert_eq!(scroll_window(13, 0, 5), 0);
        assert_eq!(scroll_window(13, 5, 0), 0);
        assert_eq!(scroll_window(13, 5, 4), 0);
        assert_eq!(scroll_window(13, 5, 5), 1);
        assert_eq!(scroll_window(13, 5, 9), 5);
        assert_eq!(scroll_window(13, 5, 12), 8);
        assert_eq!(scroll_window(13, 5, 99), 8);
        assert_eq!(scroll_window(3, 10, 2), 0);
        // Selection always ends up inside [offset, offset+visible).
        for selected in 0..13 {
            for visible in 1..=13 {
                let off = scroll_window(13, visible, selected);
                assert!(
                    selected >= off && selected < off + visible,
                    "sel {selected} vis {visible} off {off}"
                );
            }
        }
    }

    #[test]
    fn slider_filled_handles_bounds_and_degenerate_cases() {
        assert_eq!(slider_filled(1.0, (0.0, 2.0), 10), 5);
        assert_eq!(slider_filled(0.0, (0.0, 2.0), 10), 0);
        assert_eq!(slider_filled(2.0, (0.0, 2.0), 10), 10);
        assert_eq!(slider_filled(-5.0, (0.0, 2.0), 10), 0);
        assert_eq!(slider_filled(99.0, (0.0, 2.0), 10), 10);
        assert_eq!(slider_filled(1.0, (0.0, 2.0), 0), 0);
        assert_eq!(slider_filled(f32::NAN, (0.0, 2.0), 10), 0);
        assert_eq!(slider_filled(1.0, (2.0, 2.0), 10), 0);
        // Default wind_bias 0.3 in -1..1.
        assert_eq!(slider_filled(0.3, (-1.0, 1.0), 10), 7); // 0.65 * 10 = 6.5 -> 7
    }

    #[test]
    fn format_value_uses_two_decimals_and_signs() {
        assert_eq!(format_value(1.0, false), "1.00");
        assert_eq!(format_value(0.3, true), "+0.30");
        assert_eq!(format_value(-0.45, true), "-0.45");
        assert_eq!(format_value(-0.0, true), "+0.00");
        assert_eq!(format_value(2.0, false), "2.00");
    }
}
