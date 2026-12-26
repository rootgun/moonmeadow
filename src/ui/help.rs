//! Help overlay: keymap list and a short description of the current scene.

use std::fmt::Write as _;

use crate::params::SceneParams;
use crate::term::Cell;

use super::layout::{
    ACCENT, DIM, FmtBuf, LABEL, PANEL_BG, RowPainter, VALUE, centered_rect, draw_panel_frame,
};

/// Preferred panel size in cells.
pub const WANT_W: u16 = 64;
pub const WANT_H: u16 = 16;

/// Everything the help overlay needs to draw itself.
#[derive(Clone, Copy, Debug)]
pub struct HelpView<'a> {
    pub seed: u64,
    pub preset_label: &'a str,
    pub scene: &'a SceneParams,
}

/// Approximate time for the meadow to reach maturity (`≈ 6 s / growth_speed`).
pub fn maturity_seconds(scene: &SceneParams) -> f32 {
    let speed = scene.growth_speed;
    if speed.is_finite() && speed > 0.0 {
        6.0 / speed
    } else {
        6.0
    }
}

/// Key rows shown in the help panel, in order (rendered on lines 1..=8).
const KEY_ROWS: [(&str, &str); 8] = [
    ("q / Ctrl+C", "quit"),
    ("space", "pause / resume"),
    ("g", "regrow the meadow"),
    ("r", "new seed"),
    ("s", "settings"),
    ("?", "help"),
    ("Esc", "close overlay"),
    ("w", "save config (in settings)"),
];
const ABOUT_LINE: &str = "twin red crescents over a glowing, wind-blown meadow.";
const FOOTER_LINE: &str = "Esc close · s settings";
/// Row indices inside the panel's content area.
const ABOUT_ROW: u16 = 10;
const ABOUT_LINE_ROW: u16 = 11;
const FOOTER_ROW: u16 = 13;
/// Total content lines (2 borders + 14 = the 16-row preferred panel).
const CONTENT_ROWS: u16 = 14;

/// Paint the help overlay onto `cells` (`cols × rows`).
pub fn draw(cells: &mut [Cell], cols: u16, rows: u16, view: &HelpView<'_>) {
    if cols == 0 || rows == 0 || cells.is_empty() {
        return;
    }
    let rect = centered_rect(cols, rows, WANT_W, WANT_H);
    draw_panel_frame(cells, cols, rows, rect, "moonmeadow", "help");
    if rect.w < 3 || rect.h < 3 {
        return;
    }

    let inner_x = rect.x + 1;
    let inner_w = rect.w - 2;
    let inner_y = rect.y + 1;
    let inner_h = rect.h - 2;
    let (content_x, content_w) = if inner_w >= 12 {
        (inner_x + 2, inner_w - 4)
    } else {
        (inner_x, inner_w)
    };
    let limit = content_x.saturating_add(content_w);
    // Key column width: 14 (keys padded, one blank column before the
    // descriptions) when there is room; scaled down on narrow panels so a
    // long key clips inside its column and still leaves a gap.
    let key_w = if content_w >= 14 {
        14.min(content_w - 3)
    } else if content_w >= 8 {
        content_w / 2
    } else {
        0
    };

    // Format the dynamic scene line on the stack: no per-frame allocations.
    let mut about_buf = FmtBuf::<96>::new();
    let maturity = maturity_seconds(view.scene);
    let _ = write!(
        about_buf,
        "seed {} · preset {} · maturity ~{:.1}s",
        view.seed, view.preset_label, maturity
    );
    let about = about_buf.as_str();

    let visible_rows = inner_h.min(CONTENT_ROWS);
    for i in 0..visible_rows {
        let y = inner_y + i;
        if (1..=KEY_ROWS.len() as u16).contains(&i) {
            let (key, desc) = KEY_ROWS[(i - 1) as usize];
            if key_w > 0 {
                // One column before the description stays blank.
                let key_limit = content_x + key_w.saturating_sub(1);
                {
                    let mut kp = RowPainter::new(cells, cols, y, content_x, key_limit);
                    kp.write(key, ACCENT, PANEL_BG);
                }
                let mut dp = RowPainter::new(cells, cols, y, content_x + key_w, limit);
                dp.write(desc, VALUE, PANEL_BG);
            } else {
                let tiny_key_w = content_w.saturating_sub(4).max(1).min(content_w);
                {
                    let mut kp = RowPainter::new(cells, cols, y, content_x, content_x + tiny_key_w);
                    kp.write(key, ACCENT, PANEL_BG);
                }
                let mut dp = RowPainter::new(cells, cols, y, content_x + tiny_key_w + 1, limit);
                dp.write(desc, VALUE, PANEL_BG);
            }
        } else if i == ABOUT_ROW {
            let mut p = RowPainter::new(cells, cols, y, content_x, limit);
            p.write(about, LABEL, PANEL_BG);
        } else if i == ABOUT_LINE_ROW {
            let mut p = RowPainter::new(cells, cols, y, content_x, limit);
            p.write(ABOUT_LINE, LABEL, PANEL_BG);
        } else if i == FOOTER_ROW {
            let mut p = RowPainter::new(cells, cols, y, content_x, limit);
            p.write(FOOTER_LINE, DIM, PANEL_BG);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Rgb;
    use crate::params::Preset;

    fn grid(cols: u16, rows: u16) -> Vec<Cell> {
        vec![Cell::blank(Rgb::BLACK); cols as usize * rows as usize]
    }

    fn row_text(cells: &[Cell], cols: u16, y: u16) -> String {
        (0..cols)
            .map(|x| cells[y as usize * cols as usize + x as usize].ch)
            .collect()
    }

    fn all_text(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.ch).collect()
    }

    #[test]
    fn maturity_is_inverse_growth_speed() {
        let mut scene = SceneParams::default();
        assert!((maturity_seconds(&scene) - 6.0).abs() < 1e-6);
        scene.growth_speed = 2.0;
        assert!((maturity_seconds(&scene) - 3.0).abs() < 1e-6);
        scene.growth_speed = 0.0;
        assert_eq!(maturity_seconds(&scene), 6.0);
        scene.growth_speed = f32::NAN;
        assert_eq!(maturity_seconds(&scene), 6.0);
    }

    #[test]
    fn wide_panel_lists_keymap_and_scene_info() {
        let scene = Preset::Tempest.params();
        let mut cells = grid(80, 24);
        draw(
            &mut cells,
            80,
            24,
            &HelpView {
                seed: 4242,
                preset_label: "Tempest",
                scene: &scene,
            },
        );
        let text = all_text(&cells);
        for needle in [
            "moonmeadow",
            "help",
            "q / Ctrl+C",
            "quit",
            "space",
            "pause / resume",
            "g",
            "regrow the meadow",
            "r",
            "new seed",
            "s",
            "settings",
            "?",
            "Esc",
            "close overlay",
            "w",
            "save config (in settings)",
            "seed 4242",
            "preset Tempest",
            "maturity ~",
            "twin red crescents over a glowing, wind-blown meadow.",
            "Esc close · s settings",
        ] {
            assert!(text.contains(needle), "help overlay missing {needle:?}");
        }
        // Growth speed 1.35 -> 6 / 1.35 = 4.44 -> ~4.4s.
        assert!(text.contains("~4.4s"), "expected maturity text in {text:?}");

        // Centered 64x16 in 80x24 -> x=8, y=4.
        assert_eq!(cells[4 * 80 + 8].ch, '┌');
        assert_eq!(cells[(4 + 15) * 80 + (8 + 63)].ch, '┘');
        let top = row_text(&cells, 80, 4);
        assert!(top.contains("moonmeadow · help"));
        // Key column coloured accent, description bright.
        let key_row = row_text(&cells, 80, 4 + 1 + 1); // line 1 = "q / Ctrl+C"
        assert!(key_row.contains("q / Ctrl+C"));
        let q_cell = (0..80)
            .map(|x| cells[(4 + 2) * 80 + x])
            .find(|c| c.ch == 'q')
            .unwrap();
        assert_eq!(q_cell.fg, ACCENT);
        // Outside the panel is untouched.
        assert_eq!(cells[0], Cell::blank(Rgb::BLACK));
    }

    #[test]
    fn tiny_and_odd_viewports_never_panic() {
        let scene = SceneParams::default();
        let v = HelpView {
            seed: 1337,
            preset_label: "Reference",
            scene: &scene,
        };
        for (cols, rows) in [
            (0u16, 0u16),
            (1, 1),
            (2, 2),
            (3, 3),
            (5, 4),
            (8, 2),
            (20, 5),
            (40, 12),
            (64, 16),
            (200, 60),
            (1, 50),
            (90, 1),
        ] {
            let mut cells = grid(cols, rows);
            draw(&mut cells, cols, rows, &v);
            for c in &cells {
                let cp = c.ch as u32;
                assert!(
                    c.ch.is_ascii() || (0x2500..=0x259f).contains(&cp) || cp == 0x00b7,
                    "unexpected glyph {:?}",
                    c.ch
                );
            }
        }
    }

    #[test]
    fn small_panel_clips_lines_instead_of_overflowing() {
        let scene = SceneParams::default();
        let mut cells = grid(20, 5);
        draw(
            &mut cells,
            20,
            5,
            &HelpView {
                seed: 1337,
                preset_label: "Reference",
                scene: &scene,
            },
        );
        // 20x5 -> 20x5 panel, 3 inner rows: blank + first two key rows.
        let all = all_text(&cells);
        assert!(all.contains("q / Ctrl+C"));
        assert!(all.contains("space"));
        assert!(!all.contains("maturity"), "later lines are clipped");
        let top = row_text(&cells, 20, 0);
        assert!(top.starts_with("┌─ moonmeadow"));
        assert!(top.ends_with('┐'));
        let bottom = row_text(&cells, 20, 4);
        assert!(bottom.starts_with('└'));
        assert!(bottom.ends_with('┘'));
        // Controls a very small panel can show: key + clipped description.
        let mut cells = grid(14, 4);
        draw(
            &mut cells,
            14,
            4,
            &HelpView {
                seed: 7,
                preset_label: "Custom",
                scene: &scene,
            },
        );
        let all = all_text(&cells);
        assert!(all.contains("q /"));
        assert!(all.contains("quit"));
    }

    #[test]
    fn help_text_is_ascii_or_allowed_single_width_glyphs() {
        let mut about = FmtBuf::<96>::new();
        let _ = write!(
            about,
            "seed {} · preset Reference · maturity ~{:.1}s",
            1337u64, 6.0f32
        );
        let mut texts: Vec<&str> = KEY_ROWS.iter().flat_map(|(k, d)| [*k, *d]).collect();
        texts.extend([ABOUT_LINE, FOOTER_LINE, about.as_str()]);
        for text in texts {
            for ch in text.chars() {
                assert!(
                    ch.is_ascii() || ch == '·',
                    "unexpected glyph {ch:?} in help text"
                );
            }
        }
    }
}
