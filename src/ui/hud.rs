//! One-row status bar drawn on the last terminal row when the HUD is on and
//! no overlay is open.

use std::fmt::Write as _;

use crate::term::Cell;

use super::layout::{ACCENT, DIM, FmtBuf, LABEL, PANEL_BG, RED, RowPainter, VALUE};

/// Compact key hints shown at the right end of the HUD when there is room.
pub const HINTS: &str = "s settings · ? help · q quit";

/// Everything the HUD needs to draw itself.
#[derive(Clone, Copy, Debug)]
pub struct HudView {
    pub seed: u64,
    pub t: f32,
    pub fps: u32,
    pub paused: bool,
}

/// Paint the HUD bar onto the last row of `cells` (`cols × rows`).
pub fn draw(cells: &mut [Cell], cols: u16, rows: u16, view: &HudView) {
    if cols == 0 || rows == 0 || cells.is_empty() {
        return;
    }
    let y = rows - 1;

    // Clear the whole row to the dark HUD background first.
    {
        let mut clear = RowPainter::new(cells, cols, y, 0, cols);
        clear.fill_remaining(' ', PANEL_BG, PANEL_BG);
    }

    // Stack formatting keeps the per-frame HUD free of heap allocations.
    let t = view.t.max(0.0);
    let mut seed_buf = FmtBuf::<24>::new();
    let mut t_buf = FmtBuf::<24>::new();
    let mut fps_buf = FmtBuf::<12>::new();
    let _ = write!(seed_buf, "{}", view.seed);
    let _ = write!(t_buf, "{t:.1}s");
    let _ = write!(fps_buf, "{}", view.fps);
    let seed_text = seed_buf.as_str();
    let t_text = t_buf.as_str();
    let fps_text = fps_buf.as_str();
    const BADGE: &str = " paused ";
    // Normally the paused badge follows the fps segment. If the terminal is
    // too narrow for that, move it right after the brand so it stays visible
    // instead of being clipped off the right edge.
    let before_badge = " moonmeadow".len()
        + " seed ".len()
        + seed_text.len()
        + " · ".len()
        + "t ".len()
        + t_text.len()
        + " · ".len()
        + fps_text.len()
        + " fps".len();
    let badge_after_fps = cols as usize >= before_badge + 1 + BADGE.len();

    let left_x;
    {
        let mut p = RowPainter::new(cells, cols, y, 0, cols);
        p.write(" moonmeadow", ACCENT, PANEL_BG);
        if view.paused && !badge_after_fps {
            p.write(" ", PANEL_BG, PANEL_BG);
            p.write(BADGE, PANEL_BG, RED);
        }
        p.write(" seed ", LABEL, PANEL_BG);
        p.write(seed_text, VALUE, PANEL_BG);
        p.write(" · ", DIM, PANEL_BG);
        p.write("t ", LABEL, PANEL_BG);
        p.write(t_text, VALUE, PANEL_BG);
        p.write(" · ", DIM, PANEL_BG);
        p.write(fps_text, VALUE, PANEL_BG);
        p.write(" fps", LABEL, PANEL_BG);
        if view.paused && badge_after_fps {
            p.write(" ", PANEL_BG, PANEL_BG);
            p.write(BADGE, PANEL_BG, RED);
        }
        left_x = p.x();
    }

    let hint_len = HINTS.chars().count() as u16;
    // Prefer right-aligning the hints with a one-column margin; if that does
    // not fit, append them (clipped) after the status segments; otherwise
    // drop them.
    if cols >= left_x.saturating_add(hint_len).saturating_add(3) {
        let hint_x = cols - hint_len - 1;
        let mut p = RowPainter::new(cells, cols, y, hint_x, cols - 1);
        p.write(HINTS, LABEL, PANEL_BG);
    } else if cols >= left_x.saturating_add(2 + 8) {
        let mut p = RowPainter::new(cells, cols, y, left_x + 2, cols);
        p.write(HINTS, LABEL, PANEL_BG);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rgb;

    fn grid(cols: u16, rows: u16) -> Vec<Cell> {
        vec![Cell::blank(Rgb::BLACK); cols as usize * rows as usize]
    }

    fn row_text(cells: &[Cell], cols: u16, y: u16) -> String {
        (0..cols)
            .map(|x| cells[y as usize * cols as usize + x as usize].ch)
            .collect()
    }

    #[test]
    fn hud_renders_on_last_row_and_leaves_scene_rows_alone() {
        let (cols, rows) = (80u16, 6u16);
        let mut cells = grid(cols, rows);
        draw(
            &mut cells,
            cols,
            rows,
            &HudView {
                seed: 1337,
                t: 4.24,
                fps: 60,
                paused: false,
            },
        );
        let hud = row_text(&cells, cols, rows - 1);
        assert!(hud.starts_with(" moonmeadow "), "hud: {hud:?}");
        assert!(hud.contains("seed 1337"));
        assert!(hud.contains("t 4.2s"));
        assert!(hud.contains("60 fps"));
        assert!(hud.contains("s settings · ? help · q quit"));
        assert!(!hud.contains("paused"));
        // Hints are right-aligned with a one-column right margin.
        assert_eq!(hud.chars().count(), cols as usize);
        assert!(
            hud.ends_with("q quit "),
            "hud tail: {:?}",
            &hud[hud.len() - 10..]
        );

        // Every last-row cell has the dark HUD background.
        for x in 0..cols {
            let c = cells[(rows - 1) as usize * cols as usize + x as usize];
            assert_eq!(c.bg, PANEL_BG, "x={x}");
        }
        // Earlier rows are untouched.
        let scene_len = (rows - 1) as usize * cols as usize;
        for cell in &cells[..scene_len] {
            assert_eq!(*cell, Cell::blank(Rgb::BLACK));
        }
        // Accent name is actually coloured accent.
        let m = cells[(rows - 1) as usize * cols as usize + 1];
        assert_eq!(m.ch, 'm');
        assert_eq!(m.fg, ACCENT);
    }

    #[test]
    fn paused_badge_is_red_and_reads_paused() {
        let (cols, rows) = (100u16, 4u16);
        let mut cells = grid(cols, rows);
        draw(
            &mut cells,
            cols,
            rows,
            &HudView {
                seed: 9,
                t: 0.0,
                fps: 30,
                paused: true,
            },
        );
        let hud = row_text(&cells, cols, rows - 1);
        assert!(hud.contains(" paused "), "hud: {hud:?}");
        assert!(hud.contains("t 0.0s"));
        assert!(hud.contains("30 fps"));
        let base = (rows - 1) as usize * cols as usize;
        let badge: Vec<Cell> = (0..cols)
            .map(|x| cells[base + x as usize])
            .filter(|c| c.bg == RED)
            .collect();
        let badge_text: String = badge.iter().map(|c| c.ch).collect();
        assert_eq!(badge_text, " paused ");
        assert!(badge.iter().all(|c| c.fg == PANEL_BG));
    }

    #[test]
    fn narrow_hud_truncates_without_panicking() {
        let base_view = HudView {
            seed: 1337,
            t: 12.3,
            fps: 60,
            paused: false,
        };
        for cols in 0..=100u16 {
            let rows = 3u16;
            let mut cells = grid(cols, rows);
            draw(&mut cells, cols, rows, &base_view);
            for c in &cells {
                assert!(
                    c.ch.is_ascii() || c.ch == '·',
                    "unexpected glyph {:?} at cols={cols}",
                    c.ch
                );
            }
            if cols > 0 {
                for x in 0..cols {
                    assert_eq!(cells[2 * cols as usize + x as usize].bg, PANEL_BG);
                }
            }
        }
        // At 20 columns the name still leads the bar.
        let mut cells = grid(20, 2);
        draw(&mut cells, 20, 2, &base_view);
        let hud = row_text(&cells, 20, 1);
        assert!(hud.starts_with(" moonmeadow"));
        // At 60 columns hints are clipped rather than overflowing.
        let mut cells = grid(60, 2);
        draw(&mut cells, 60, 2, &base_view);
        let hud = row_text(&cells, 60, 1);
        assert_eq!(hud.chars().count(), 60);
        assert!(hud.contains("s settings"));
        assert!(!hud.contains("q quit"), "hints must be clipped: {hud:?}");
    }

    #[test]
    fn zero_and_tiny_viewports_are_safe() {
        let v = HudView {
            seed: 1,
            t: 0.5,
            fps: 60,
            paused: true,
        };
        let mut empty: Vec<Cell> = Vec::new();
        draw(&mut empty, 0, 0, &v);
        let mut one = grid(1, 1);
        draw(&mut one, 1, 1, &v);
        assert_eq!(one[0].bg, PANEL_BG);
        // cols > 0 but empty buffer is also tolerated.
        let mut none: Vec<Cell> = Vec::new();
        draw(&mut none, 80, 24, &v);
    }
}
