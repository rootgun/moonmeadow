//! Settings overlay: preset selector, 11 visual sliders and a HUD toggle.
//!
//! Drawing is pure (operates on a cell grid); the slider metadata table is
//! also used by the app for keyboard adjustments.

use crate::frame::Rgb;
use crate::params::{
    RANGE_BLOOM, RANGE_DENSITY, RANGE_GLOW, RANGE_GRASS_HEIGHT, RANGE_GROWTH_SPEED,
    RANGE_LIGHT_POOL, RANGE_MOON_GLOW, RANGE_MOON_SIZE, RANGE_WIND_BIAS, RANGE_WIND_SPEED,
    RANGE_WIND_SWAY, SceneParams,
};
use crate::term::Cell;

use super::layout::{
    ACCENT, DIM, FmtBuf, LABEL, PANEL_BG, RED, Rect, RowPainter, SEL_BG, SLIDER_FILL, TRACK, VALUE,
    centered_rect, draw_panel_frame, format_value_into, put, scroll_window, slider_filled,
};

/// Metadata for one visual slider row.
#[derive(Clone, Copy, Debug)]
pub struct SliderSpec {
    /// Row label shown in the panel.
    pub label: &'static str,
    /// Inclusive `(min, max)` bounds for the value.
    pub range: (f32, f32),
    /// Default value (`SceneParams::default()`).
    pub default: f32,
    /// Whether the formatted value shows an explicit sign (`wind_bias`).
    pub signed: bool,
    /// Read the value from scene parameters.
    pub get: fn(&SceneParams) -> f32,
    /// Write the value into scene parameters.
    pub set: fn(&mut SceneParams, f32),
}

/// The 11 visual sliders in display order.
pub const SLIDERS: [SliderSpec; 11] = [
    SliderSpec {
        label: "moon size",
        range: RANGE_MOON_SIZE,
        default: 1.0,
        signed: false,
        get: |p| p.moon_size,
        set: |p, v| p.moon_size = v,
    },
    SliderSpec {
        label: "moon glow",
        range: RANGE_MOON_GLOW,
        default: 1.0,
        signed: false,
        get: |p| p.moon_glow,
        set: |p, v| p.moon_glow = v,
    },
    SliderSpec {
        label: "density",
        range: RANGE_DENSITY,
        default: 1.0,
        signed: false,
        get: |p| p.density,
        set: |p, v| p.density = v,
    },
    SliderSpec {
        label: "grass height",
        range: RANGE_GRASS_HEIGHT,
        default: 1.0,
        signed: false,
        get: |p| p.grass_height,
        set: |p, v| p.grass_height = v,
    },
    SliderSpec {
        label: "growth speed",
        range: RANGE_GROWTH_SPEED,
        default: 1.0,
        signed: false,
        get: |p| p.growth_speed,
        set: |p, v| p.growth_speed = v,
    },
    SliderSpec {
        label: "wind sway",
        range: RANGE_WIND_SWAY,
        default: 1.0,
        signed: false,
        get: |p| p.wind_sway,
        set: |p, v| p.wind_sway = v,
    },
    SliderSpec {
        label: "wind speed",
        range: RANGE_WIND_SPEED,
        default: 1.0,
        signed: false,
        get: |p| p.wind_speed,
        set: |p, v| p.wind_speed = v,
    },
    SliderSpec {
        label: "wind bias",
        range: RANGE_WIND_BIAS,
        default: 0.3,
        signed: true,
        get: |p| p.wind_bias,
        set: |p, v| p.wind_bias = v,
    },
    SliderSpec {
        label: "glow",
        range: RANGE_GLOW,
        default: 1.0,
        signed: false,
        get: |p| p.glow,
        set: |p, v| p.glow = v,
    },
    SliderSpec {
        label: "bloom",
        range: RANGE_BLOOM,
        default: 1.0,
        signed: false,
        get: |p| p.bloom,
        set: |p, v| p.bloom = v,
    },
    SliderSpec {
        label: "light pool",
        range: RANGE_LIGHT_POOL,
        default: 1.0,
        signed: false,
        get: |p| p.light_pool,
        set: |p, v| p.light_pool = v,
    },
];

/// Total number of selectable settings rows: preset + 11 sliders + HUD.
pub const SETTINGS_ROWS: usize = 13;
/// Index of the preset selector row.
pub const PRESET_ROW: usize = 0;
/// Index of the HUD toggle row.
pub const HUD_ROW: usize = SETTINGS_ROWS - 1;

/// Preferred panel size in cells.
pub const WANT_W: u16 = 64;
pub const WANT_H: u16 = 17;
/// Maximum width of a slider track in cells. The track stays adaptive on
/// narrow panels and caps at this width on wide ones; labels stay left-aligned
/// and values stay right-aligned against the content edge.
pub const MAX_SLIDER_W: u16 = 18;

/// Footer key hints shown when the panel is tall enough.
pub const HINTS: &str = "Up/Down select · Left/Right adjust · w save · Esc close";

/// A rendered save status line with success/error colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusLine<'a> {
    pub text: &'a str,
    pub error: bool,
}

/// Everything the settings overlay needs to draw itself.
#[derive(Clone, Copy, Debug)]
pub struct SettingsView<'a> {
    pub selected: usize,
    pub preset_label: &'a str,
    pub scene: &'a SceneParams,
    pub hud: bool,
    pub status: Option<StatusLine<'a>>,
}

/// Computed geometry for the settings panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsLayout {
    pub rect: Rect,
    /// First column of row content (after border, padding and marker).
    pub content_x: u16,
    /// Width available for row content.
    pub content_w: u16,
    /// Column of the `>` selection marker, when there is room for it.
    pub marker_x: Option<u16>,
    /// First row of the scrollable settings list.
    pub row_y: u16,
    /// Number of visible settings rows.
    pub row_h: u16,
    /// Row for the footer hints, when shown.
    pub hint_y: Option<u16>,
    /// Row for the save status, when shown.
    pub status_y: Option<u16>,
    /// First column of footer text.
    pub footer_x: u16,
    /// Width available for footer text.
    pub footer_w: u16,
}

/// Column layout for one settings row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowColumns {
    pub label_w: u16,
    pub slider_x: u16,
    pub slider_w: u16,
    pub value_x: u16,
    pub value_w: u16,
    pub has_slider: bool,
    pub has_value: bool,
}

/// Compute the panel geometry for a `cols × rows` viewport.
pub fn settings_layout(cols: u16, rows: u16) -> SettingsLayout {
    let rect = centered_rect(cols, rows, WANT_W, WANT_H);
    if rect.w < 3 || rect.h < 3 {
        return SettingsLayout {
            rect,
            content_x: rect.x,
            content_w: 0,
            marker_x: None,
            row_y: rect.y,
            row_h: 0,
            hint_y: None,
            status_y: None,
            footer_x: rect.x,
            footer_w: 0,
        };
    }
    let inner_x = rect.x + 1;
    let inner_w = rect.w - 2;
    let inner_h = rect.h - 2;

    let (marker_x, content_x, content_w) = if inner_w >= 24 {
        (Some(inner_x), inner_x + 2, inner_w - 3)
    } else {
        (None, inner_x, inner_w)
    };

    let (show_hints, show_status) = if rect.h >= 10 {
        (true, true)
    } else if rect.h >= 8 {
        (true, false)
    } else {
        (false, false)
    };
    let footer_rows = u16::from(show_hints) + u16::from(show_status);
    let row_h = inner_h.saturating_sub(footer_rows);
    let row_y = rect.y + 1;
    let mut next_y = row_y + row_h;
    let hint_y = if show_hints {
        let y = next_y;
        next_y += 1;
        Some(y)
    } else {
        None
    };
    let status_y = if show_status { Some(next_y) } else { None };

    SettingsLayout {
        rect,
        content_x,
        content_w,
        marker_x,
        row_y,
        row_h,
        hint_y,
        status_y,
        footer_x: content_x,
        footer_w: content_w,
    }
}

/// Column layout for row content of width `content_w` starting at `content_x`.
///
/// Wide rows show `label  slider  value` with the track capped at
/// [`MAX_SLIDER_W`] cells (leaving breathing room before the right-aligned
/// value); medium rows show `label  value`; tiny rows show a clipped label
/// only.
pub fn row_columns(content_x: u16, content_w: u16) -> RowColumns {
    const LABEL_W: u16 = 12;
    const VALUE_W: u16 = 5;
    if content_w >= 22 {
        let gap = 2;
        let slider_x = content_x + LABEL_W + gap;
        let available = content_w - LABEL_W - gap - gap - VALUE_W;
        let slider_w = available.min(MAX_SLIDER_W);
        let value_x = content_x + content_w - VALUE_W;
        RowColumns {
            label_w: LABEL_W,
            slider_x,
            slider_w,
            value_x,
            value_w: VALUE_W,
            has_slider: true,
            has_value: true,
        }
    } else if content_w >= 8 {
        let label_w = content_w - VALUE_W - 1;
        RowColumns {
            label_w,
            slider_x: content_x + content_w,
            slider_w: 0,
            value_x: content_x + content_w - VALUE_W,
            value_w: VALUE_W,
            has_slider: false,
            has_value: true,
        }
    } else {
        RowColumns {
            label_w: content_w,
            slider_x: content_x + content_w,
            slider_w: 0,
            value_x: content_x + content_w,
            value_w: 0,
            has_slider: false,
            has_value: false,
        }
    }
}

/// Paint the settings overlay onto `cells` (`cols × rows`).
pub fn draw(cells: &mut [Cell], cols: u16, rows: u16, view: &SettingsView<'_>) {
    if cols == 0 || rows == 0 || cells.is_empty() {
        return;
    }
    let layout = settings_layout(cols, rows);
    draw_panel_frame(cells, cols, rows, layout.rect, "moonmeadow", "settings");
    if layout.row_h == 0 || layout.content_w == 0 {
        return;
    }

    let selected = view.selected.min(SETTINGS_ROWS - 1);
    let offset = scroll_window(SETTINGS_ROWS, layout.row_h as usize, selected);
    let cols_info = row_columns(layout.content_x, layout.content_w);
    let inner_left = layout.rect.x + 1;
    let inner_right = layout.rect.right() - 1;

    for i in 0..layout.row_h {
        let row_idx = offset + i as usize;
        if row_idx >= SETTINGS_ROWS {
            break;
        }
        let y = layout.row_y + i;
        let is_selected = row_idx == selected;
        let bg = if is_selected { SEL_BG } else { PANEL_BG };
        if is_selected {
            let mut highlight = RowPainter::new(cells, cols, y, inner_left, inner_right);
            highlight.fill_remaining(' ', SEL_BG, SEL_BG);
            if let Some(mx) = layout.marker_x {
                put(cells, cols, rows, mx, y, Cell::glyph('>', ACCENT, SEL_BG));
            }
        }
        draw_row(
            cells,
            cols,
            y,
            layout.content_x,
            layout.content_w,
            &cols_info,
            row_idx,
            view,
            is_selected,
            bg,
        );
    }

    if let Some(hy) = layout.hint_y {
        let mut p = RowPainter::new(
            cells,
            cols,
            hy,
            layout.footer_x,
            layout.footer_x.saturating_add(layout.footer_w),
        );
        p.write(HINTS, DIM, PANEL_BG);
    }
    if let Some(sy) = layout.status_y
        && let Some(status) = &view.status
    {
        let mut p = RowPainter::new(
            cells,
            cols,
            sy,
            layout.footer_x,
            layout.footer_x.saturating_add(layout.footer_w),
        );
        let color = if status.error { RED } else { ACCENT };
        p.write(status.text, color, PANEL_BG);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    cells: &mut [Cell],
    cols: u16,
    y: u16,
    content_x: u16,
    content_w: u16,
    c: &RowColumns,
    row_idx: usize,
    view: &SettingsView<'_>,
    selected: bool,
    bg: Rgb,
) {
    let limit = content_x.saturating_add(content_w);
    let label_fg = if selected { VALUE } else { LABEL };
    let mut p = RowPainter::new(cells, cols, y, content_x, limit);

    if row_idx == PRESET_ROW {
        p.write("preset", label_fg, bg);
        let selector_x = if content_w >= 40 {
            c.slider_x
        } else {
            content_x + 7.min(content_w)
        };
        p.set_x(selector_x);
        p.write("< ", ACCENT, bg);
        p.write(view.preset_label, VALUE, bg);
        p.write(" >", ACCENT, bg);
        return;
    }

    if row_idx == HUD_ROW {
        p.write("HUD", label_fg, bg);
        let toggle_x = if c.has_slider {
            c.slider_x
        } else if c.has_value {
            c.value_x
        } else {
            content_x + 4.min(content_w)
        };
        p.set_x(toggle_x);
        p.write("[", LABEL, bg);
        if view.hud {
            p.write("on", ACCENT, bg);
        } else {
            p.write("off", LABEL, bg);
        }
        p.write("]", LABEL, bg);
        return;
    }

    let spec = &SLIDERS[row_idx - 1];
    let value = (spec.get)(view.scene);
    p.write(spec.label, label_fg, bg);
    if c.has_slider {
        p.set_x(c.slider_x);
        let filled = slider_filled(value, spec.range, c.slider_w);
        // Unselected bars use a calm muted green; only the selected row's
        // fill uses the bright accent lime and gets a soft `▓` knob capping
        // the leading edge of the bar.
        let fill_fg = if selected { ACCENT } else { SLIDER_FILL };
        for i in 0..c.slider_w {
            let cell = if i < filled {
                Cell::glyph('█', fill_fg, bg)
            } else if selected && i == filled {
                Cell::glyph('▓', ACCENT, bg)
            } else {
                Cell::glyph('░', TRACK, bg)
            };
            p.put(cell);
        }
    }
    if c.has_value {
        p.set_x(c.value_x);
        let mut value_buf = FmtBuf::<16>::new();
        let text = format_value_into(value, spec.signed, &mut value_buf);
        let len = text.len() as u16;
        if len < c.value_w {
            p.fill(c.value_w - len, ' ', VALUE, bg);
        }
        p.write(text, VALUE, bg);
    }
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

    fn all_text(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.ch).collect()
    }

    fn view<'a>(scene: &'a SceneParams, preset_label: &'a str) -> SettingsView<'a> {
        SettingsView {
            selected: 0,
            preset_label,
            scene,
            hud: true,
            status: None,
        }
    }

    #[test]
    fn slider_table_matches_defaults_and_ranges() {
        assert_eq!(SLIDERS.len(), 11);
        assert_eq!(SETTINGS_ROWS, SLIDERS.len() + 2);
        assert_eq!(HUD_ROW, 12);
        let defaults = SceneParams::default();
        for spec in &SLIDERS {
            assert_eq!(
                (spec.get)(&defaults),
                spec.default,
                "default for {}",
                spec.label
            );
            assert_eq!(spec.label, spec.label.trim().to_ascii_lowercase());
            assert!(
                spec.label.chars().count() <= 12,
                "label too long: {}",
                spec.label
            );
            assert!(spec.label.chars().all(|c| c.is_ascii() && !c.is_control()));
            // Every default lies within its range.
            assert!(spec.default >= spec.range.0 && spec.default <= spec.range.1);
            // Setter and getter agree.
            let mut p = SceneParams::default();
            (spec.set)(&mut p, spec.range.0);
            assert_eq!((spec.get)(&p), spec.range.0);
            (spec.set)(&mut p, spec.range.1);
            assert_eq!((spec.get)(&p), spec.range.1);
        }
        assert!(SLIDERS[7].signed, "wind_bias is signed");
        assert_eq!(SLIDERS.iter().filter(|s| s.signed).count(), 1);
    }

    #[test]
    fn overlay_glyphs_are_single_width() {
        let scene = SceneParams::default();
        let mut cells = grid(80, 24);
        draw(
            &mut cells,
            80,
            24,
            &SettingsView {
                selected: 7,
                preset_label: "Custom",
                scene: &scene,
                hud: false,
                status: Some(StatusLine {
                    text: "saved to /tmp/x.toml",
                    error: false,
                }),
            },
        );
        for c in &cells {
            let cp = c.ch as u32;
            assert!(
                c.ch.is_ascii()
                    || (0x2500..=0x257f).contains(&cp)
                    || (0x2580..=0x259f).contains(&cp)
                    || cp == 0x00b7,
                "unexpected glyph {:?} U+{:04X}",
                c.ch,
                cp
            );
        }
    }

    #[test]
    fn wide_panel_shows_title_rows_hints_and_values() {
        let scene = SceneParams::default();
        let mut cells = grid(80, 24);
        draw(&mut cells, 80, 24, &view(&scene, "Reference"));
        let text = all_text(&cells);
        assert!(text.contains("moonmeadow"));
        assert!(text.contains("settings"));
        assert!(text.contains("preset"));
        assert!(text.contains("< Reference >"));
        assert!(text.contains("moon size"));
        assert!(text.contains("light pool"));
        assert!(text.contains("HUD"));
        assert!(text.contains("[on]"));
        assert!(text.contains("1.00"));
        assert!(text.contains("+0.30"));
        assert!(text.contains("Up/Down select · Left/Right adjust · w save · Esc close"));
        // Panel is centered: 64 wide in 80 -> x=8, 17 tall in 24 -> y=3.
        assert_eq!(cells[3 * 80 + 8].ch, '┌');
        assert_eq!(cells[(3 + 16) * 80 + (8 + 63)].ch, '┘');
        // Selected row has the highlight background and marker.
        let row1 = row_text(&cells, 80, 4);
        assert!(row1.contains("> preset"), "row1: {row1:?}");
        assert_eq!(cells[4 * 80 + 9].bg, SEL_BG);
        assert_eq!(cells[4 * 80 + 9].ch, '>');
        // Hints are on row 3+14=17, status row reserved blank on 18.
        let hint_row = row_text(&cells, 80, 17);
        assert!(hint_row.contains("Up/Down select"));
        let status_row = row_text(&cells, 80, 18);
        assert!(
            status_row.trim_matches(|c| c == '│' || c == ' ').is_empty(),
            "status row should be empty without a save: {status_row:?}"
        );
        // Outside the panel the scene cells remain untouched (black blank).
        assert_eq!(cells[0], Cell::blank(Rgb::BLACK));
    }

    #[test]
    fn selected_row_and_status_use_palette() {
        let scene = SceneParams::default();
        let mut cells = grid(80, 24);
        draw(
            &mut cells,
            80,
            24,
            &SettingsView {
                selected: 12,
                preset_label: "Custom",
                scene: &scene,
                hud: false,
                status: Some(StatusLine {
                    text: "save failed: nope",
                    error: true,
                }),
            },
        );
        let text = all_text(&cells);
        assert!(text.contains("< Custom >"));
        assert!(text.contains("[off]"));
        assert!(text.contains("save failed: nope"));
        // Selected HUD row: y = 3 + 1 + 12 = 16.
        let marker = &cells[16 * 80 + 9];
        assert_eq!(marker.ch, '>');
        assert_eq!(marker.fg, ACCENT);
        assert_eq!(marker.bg, SEL_BG);
        // Error status is red.
        let status_row = 3 + 15; // status_y = rect.y + 15
        let first_status = (0..80)
            .map(|x| cells[status_row * 80 + x])
            .find(|c| c.ch == 's')
            .expect("status text");
        assert_eq!(first_status.fg, RED);
    }

    #[test]
    fn slider_fill_and_labels_follow_scene_values() {
        let scene = SceneParams {
            moon_size: 2.0, // upper bound -> full slider
            wind_bias: -1.0,
            ..SceneParams::default()
        };
        let mut cells = grid(80, 24);
        draw(&mut cells, 80, 24, &view(&scene, "Custom"));
        let text = all_text(&cells);
        assert!(text.contains("2.00"));
        assert!(text.contains("-1.00"));

        // Row for moon_size is rect.y + 1 + 1 = 5. Slider starts at
        // x = 8+3+12+2 = 25 and is capped at MAX_SLIDER_W = 18 cells (25..=42).
        let row = row_text(&cells, 80, 5);
        let slider_x = 25usize;
        let track_end = slider_x + MAX_SLIDER_W as usize;
        for x in slider_x..track_end {
            assert_eq!(row.chars().nth(x), Some('█'), "x={x}");
            let cell = cells[5 * 80 + x];
            assert_eq!(
                cell.fg, SLIDER_FILL,
                "unselected fill uses muted green x={x}"
            );
            assert_eq!(cell.bg, PANEL_BG);
        }
        // The track never grows past the cap: everything between it and the
        // right-aligned value column is calm panel background.
        let value_x = 8 + 3 + 59 - 5; // 65
        for x in track_end..value_x {
            let cell = cells[5 * 80 + x];
            assert_eq!(cell.ch, ' ', "breathing room at x={x}");
            assert_eq!(cell.bg, PANEL_BG);
        }
        // Value stays right-aligned against the content edge.
        let value: String = (value_x..value_x + 5)
            .map(|x| cells[5 * 80 + x].ch)
            .collect();
        assert_eq!(value, " 2.00");

        // wind_bias = -1.0 -> empty track; row y = 4 + 8 = 12.
        let bias_row = row_text(&cells, 80, 12);
        for x in slider_x..track_end {
            assert_eq!(bias_row.chars().nth(x), Some('░'), "x={x}");
            let cell = cells[12 * 80 + x];
            assert_eq!(cell.fg, TRACK);
            assert_eq!(cell.bg, PANEL_BG);
        }
        let bias_value: String = (value_x..value_x + 5)
            .map(|x| cells[12 * 80 + x].ch)
            .collect();
        assert_eq!(bias_value, "-1.00");
        // No lime from unselected slider fills anywhere in the panel.
        assert!(
            cells
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let y = i / 80;
                    y == 5 || y == 12
                })
                .all(|(_, c)| c.fg != ACCENT)
        );
    }

    #[test]
    fn selected_slider_uses_accent_fill_and_knob() {
        // selected = 1 -> moon_size row (y = 5); default 1.0 in 0.4..=2.0 is
        // 0.375 * 18 = 6.75 -> 7 filled cells, then the knob cell.
        let scene = SceneParams::default();
        let mut cells = grid(80, 24);
        let mut v = view(&scene, "Reference");
        v.selected = 1;
        draw(&mut cells, 80, 24, &v);

        let base = 5 * 80;
        let slider_x = 25usize;
        let filled = slider_filled(scene.moon_size, SLIDERS[0].range, MAX_SLIDER_W) as usize;
        assert_eq!(filled, 7);
        for i in 0..MAX_SLIDER_W as usize {
            let cell = cells[base + slider_x + i];
            assert_eq!(cell.bg, SEL_BG, "i={i}");
            if i < filled {
                assert_eq!(cell.ch, '█', "i={i}");
                assert_eq!(cell.fg, ACCENT, "selected fill must be accent at i={i}");
            } else if i == filled {
                assert_eq!(cell.ch, '▓', "knob marks the leading edge of the bar");
                assert_eq!(cell.fg, ACCENT);
            } else {
                assert_eq!(cell.ch, '░', "i={i}");
                assert_eq!(cell.fg, TRACK);
            }
        }
        // Selected row label, marker and highlight background stay intact.
        let label = cells[base + 11];
        assert_eq!(label.ch, 'm');
        assert_eq!(label.fg, VALUE);
        assert_eq!(label.bg, SEL_BG);
        let marker = cells[base + 9];
        assert_eq!(marker.ch, '>');
        assert_eq!(marker.fg, ACCENT);
        assert_eq!(marker.bg, SEL_BG);

        // Other slider rows in the same frame stay muted.
        let other = 6 * 80 + slider_x; // moon_glow row (y = 4 + 2)
        assert_eq!(cells[other].ch, '█');
        assert_eq!(cells[other].fg, SLIDER_FILL);
        assert_eq!(cells[other].bg, PANEL_BG);
        assert_ne!(cells[other].fg, ACCENT);
    }

    #[test]
    fn selected_slider_knob_handles_zero_and_full() {
        let scene = SceneParams {
            moon_size: 2.0,
            wind_bias: -1.0,
            ..SceneParams::default()
        };
        let mut cells = grid(80, 24);
        let mut v = view(&scene, "Custom");

        // Zero value on the selected row: the knob marks the bar start.
        v.selected = 8; // wind_bias row, y = 4 + 8 = 12
        draw(&mut cells, 80, 24, &v);
        let base = 12 * 80 + 25;
        assert_eq!(cells[base].ch, '▓');
        assert_eq!(cells[base].fg, ACCENT);
        assert_eq!(cells[base].bg, SEL_BG);
        for i in 1..MAX_SLIDER_W as usize {
            assert_eq!(cells[base + i].ch, '░', "i={i}");
            assert_eq!(cells[base + i].fg, TRACK);
            assert_eq!(cells[base + i].bg, SEL_BG);
        }

        // Full value on the selected row: solid accent bar, no knob needed.
        let mut cells = grid(80, 24);
        v.selected = 1; // moon_size row, y = 5
        draw(&mut cells, 80, 24, &v);
        let base = 5 * 80 + 25;
        for i in 0..MAX_SLIDER_W as usize {
            assert_eq!(cells[base + i].ch, '█', "i={i}");
            assert_eq!(cells[base + i].fg, ACCENT);
            assert_eq!(cells[base + i].bg, SEL_BG);
        }
    }

    #[test]
    fn scrolls_selection_into_view_in_short_panels() {
        // 12 rows tall -> row_h = 8, so rows 0..8 are visible initially.
        let scene = SceneParams::default();
        let mut cells = grid(40, 12);
        let mut v = view(&scene, "Reference");
        v.selected = 12;
        draw(&mut cells, 40, 12, &v);
        let text = all_text(&cells);
        assert!(text.contains("HUD"), "last row must be scrolled into view");
        assert!(text.contains("[on]"));
        assert!(text.contains("light pool"));
        assert!(!text.contains("moon size"), "first rows scroll out");
        assert!(!text.contains("preset"));

        // Selection back near the top scrolls the other way.
        let mut cells = grid(40, 12);
        v.selected = 1;
        draw(&mut cells, 40, 12, &v);
        let text = all_text(&cells);
        assert!(text.contains("preset"));
        assert!(text.contains("moon size"));
        assert!(!text.contains("light pool"));
        assert!(!text.contains("HUD"));
    }

    #[test]
    fn tiny_viewports_never_panic_and_clip() {
        let scene = SceneParams::default();
        let v = view(&scene, "Reference");
        for (cols, rows) in [
            (0u16, 0u16),
            (1, 1),
            (2, 2),
            (3, 3),
            (5, 4),
            (10, 3),
            (20, 5),
            (40, 12),
            (200, 60),
            (1, 50),
            (90, 1),
        ] {
            let mut cells = grid(cols, rows);
            draw(&mut cells, cols, rows, &v);
            // Only single-width glyphs are emitted.
            for c in &cells {
                let cp = c.ch as u32;
                assert!(c.ch.is_ascii() || (0x2500..=0x259f).contains(&cp) || cp == 0x00b7);
            }
        }
    }

    #[test]
    fn twenty_by_five_shows_labels_without_chrome_overload() {
        let scene = SceneParams::default();
        let mut cells = grid(20, 5);
        draw(&mut cells, 20, 5, &view(&scene, "Reference"));
        let all = all_text(&cells);
        assert!(all.contains("preset"));
        assert!(all.contains("moon size"));
        // No hints or status rows in a 5-row panel.
        assert!(!all.contains("Up/Down"));
        // Panel occupies the whole viewport.
        assert_eq!(cells[0].ch, '┌');
        assert_eq!(cells[4 * 20 + 19].ch, '┘');
        // Top border title got clipped to fit.
        let top = row_text(&cells, 20, 0);
        assert!(top.starts_with("┌─ moonmeadow"));
        assert!(top.ends_with('┐'));
    }

    #[test]
    fn row_columns_adaptive_thresholds() {
        // Wide panel: the track is capped at MAX_SLIDER_W and the value stays
        // right-aligned at the content edge.
        let wide = row_columns(3, 59);
        assert!(wide.has_slider && wide.has_value);
        assert_eq!(wide.label_w, 12);
        assert_eq!(wide.slider_x, 17);
        assert_eq!(MAX_SLIDER_W, 18);
        assert_eq!(wide.slider_w, MAX_SLIDER_W);
        assert_eq!(wide.value_x, 57);
        assert_eq!(wide.value_w, 5);
        assert_eq!(wide.value_x + wide.value_w, 3 + 59);
        assert!(wide.slider_x + wide.slider_w < wide.value_x);
        assert_eq!(wide.value_x - (wide.slider_x + wide.slider_w), 22);

        // The track grows with the available width right up to the cap.
        let smallest = row_columns(3, 22);
        assert!(smallest.has_slider);
        assert_eq!(smallest.slider_w, 1);
        assert_eq!(smallest.value_x, 3 + 22 - 5);
        assert_eq!(smallest.slider_x + smallest.slider_w + 2, smallest.value_x);

        let mid = row_columns(3, 35);
        assert_eq!(mid.slider_w, 35 - 21);
        assert_eq!(mid.slider_x + mid.slider_w + 2, mid.value_x);

        let at_cap = row_columns(3, 39);
        assert_eq!(at_cap.slider_w, MAX_SLIDER_W);
        assert_eq!(at_cap.slider_x + at_cap.slider_w + 2, at_cap.value_x);

        let wider = row_columns(3, 60);
        assert_eq!(wider.slider_w, MAX_SLIDER_W);
        assert_eq!(wider.value_x, 3 + 60 - 5);
        assert!(wider.slider_x + wider.slider_w < wider.value_x);

        let medium = row_columns(2, 18);
        assert!(!medium.has_slider && medium.has_value);
        assert_eq!(medium.label_w, 12);
        assert_eq!(medium.value_x, 2 + 18 - 5);

        let tiny = row_columns(4, 5);
        assert!(!tiny.has_slider && !tiny.has_value);
        assert_eq!(tiny.label_w, 5);

        // No overflow, overlap or over-wide track at any boundary width.
        for w in 0..=120u16 {
            let c = row_columns(0, w);
            if c.has_slider {
                assert_eq!(c.value_x + c.value_w, w);
                assert!(c.slider_w >= 1);
                assert!(c.slider_w <= MAX_SLIDER_W);
                assert!(c.slider_x + c.slider_w <= c.value_x);
                assert!(c.label_w + 2 + c.slider_w + 2 + c.value_w <= w);
                assert_eq!(c.slider_x, c.label_w + 2);
            }
            if c.has_value {
                assert!(c.value_x + c.value_w <= w);
                assert!(c.label_w <= c.value_x);
            }
        }
    }

    #[test]
    fn layout_geometry_for_common_sizes() {
        let l = settings_layout(80, 24);
        assert_eq!(l.rect, Rect::new(8, 3, 64, 17));
        assert_eq!(l.row_h, 13);
        assert_eq!(l.hint_y, Some(3 + 14));
        assert_eq!(l.status_y, Some(3 + 15));
        assert_eq!(l.marker_x, Some(9));
        assert_eq!(l.content_x, 11);
        assert_eq!(l.content_w, 59);

        let l = settings_layout(40, 12);
        assert_eq!(l.rect, Rect::new(0, 0, 40, 12));
        assert_eq!(l.row_h, 8);
        assert_eq!(l.hint_y, Some(9));
        assert_eq!(l.status_y, Some(10));
        assert_eq!(l.marker_x, Some(1));

        let l = settings_layout(20, 5);
        assert_eq!(l.rect, Rect::new(0, 0, 20, 5));
        assert_eq!(l.row_h, 3);
        assert_eq!(l.hint_y, None);
        assert_eq!(l.status_y, None);
        assert_eq!(l.marker_x, None);
        assert_eq!((l.content_x, l.content_w), (1, 18));

        let l = settings_layout(1, 1);
        assert_eq!(l.row_h, 0);
        assert_eq!(l.rect, Rect::new(0, 0, 1, 1));
    }
}
