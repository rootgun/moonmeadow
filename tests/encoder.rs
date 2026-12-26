//! Half-block mapping and differential ANSI encoder contract tests.

mod common;

use common::{AnsiEvent, AnsiScreen};
use moonmeadow::term::{Cell, DiffEncoder, frame_to_cells, frame_to_cells_into};
use moonmeadow::{Frame, Rgb};

const TOP: char = '▀';
const FULL: char = '█';

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb::new(r, g, b)
}

/// A deterministic frame with both `▀` cells and equal-pixel `█` cells.
fn pattern_frame(width: u32, height: u32) -> Frame {
    let mut frame = Frame::new(width, height);
    let cell_rows = height.div_ceil(2);
    for cy in 0..cell_rows {
        for x in 0..width {
            let y_top = cy * 2;
            let top = Rgb::new(
                ((x * 41 + cy * 17 + 3) % 256) as u8,
                ((x * 13 + cy * 53 + 7) % 256) as u8,
                ((x * 29 + cy * 19 + 11) % 256) as u8,
            );
            frame.set_pixel(x, y_top, top);
            let y_bottom = y_top + 1;
            if y_bottom < height {
                let bottom = if x % 3 == 1 {
                    // Equal top/bottom must collapse to a full block.
                    top
                } else {
                    Rgb::new(
                        ((x * 31 + cy * 23 + 19) % 256) as u8,
                        ((x * 47 + cy * 11 + 5) % 256) as u8,
                        ((x * 7 + cy * 37 + 13) % 256) as u8,
                    )
                };
                frame.set_pixel(x, y_bottom, bottom);
            }
        }
    }
    frame
}

fn distinct_rgb(avoid: &[Rgb]) -> Rgb {
    for i in 0..=255u16 {
        let candidate = Rgb::new(i as u8, (i * 7 + 3) as u8, (255 - i) as u8);
        if !avoid.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("256 candidates must contain one not in the avoid list")
}

fn feed_ok(screen: &mut AnsiScreen, bytes: &[u8], what: &str) {
    if let Err(err) = screen.feed(bytes) {
        panic!("{what}: strict ANSI emulator rejected output: {err}\nbytes: {bytes:?}");
    }
}

fn assert_sync_wrapped(bytes: &[u8], what: &str) {
    const BEGIN: &[u8] = b"\x1b[?2026h";
    const END: &[u8] = b"\x1b[?2026l";
    assert!(
        bytes.starts_with(BEGIN),
        "{what}: output must start with synchronized-update begin; got {:?}",
        &bytes[..bytes.len().min(24)]
    );
    assert!(
        bytes.ends_with(END),
        "{what}: output must end with synchronized-update end; got {:?}",
        &bytes[bytes.len().saturating_sub(24)..]
    );
    let begin_count = bytes.windows(BEGIN.len()).filter(|w| *w == BEGIN).count();
    let end_count = bytes.windows(END.len()).filter(|w| *w == END).count();
    assert_eq!(begin_count, 1, "{what}: expected one sync begin marker");
    assert_eq!(end_count, 1, "{what}: expected one sync end marker");
}

fn moves(events: &[AnsiEvent]) -> Vec<(u16, u16)> {
    events
        .iter()
        .filter_map(|e| match e {
            AnsiEvent::Move { row, col } => Some((*row, *col)),
            _ => None,
        })
        .collect()
}

fn written_cells(events: &[AnsiEvent]) -> Vec<(u16, u16, Cell)> {
    events
        .iter()
        .filter_map(|e| match e {
            AnsiEvent::Write { row, col, cell } => Some((*row, *col, *cell)),
            _ => None,
        })
        .collect()
}

/// Check the documented "pen starts unknown, emit only changed attributes"
/// discipline using the encoder's own knowledge (not the terminal's pen).
fn assert_sgr_discipline(events: &[AnsiEvent], cols: usize, what: &str) {
    let mut known_fg: Option<Rgb> = None;
    let mut known_bg: Option<Rgb> = None;
    let mut writes = 0usize;
    for event in events {
        match event {
            AnsiEvent::Sgr { fg, bg, reset } => {
                if *reset {
                    known_fg = None;
                    known_bg = None;
                }
                if let Some(color) = fg {
                    assert_ne!(
                        known_fg,
                        Some(*color),
                        "{what}: redundant foreground SGR for {color:?} (only changed attributes may be emitted)"
                    );
                    known_fg = Some(*color);
                }
                if let Some(color) = bg {
                    assert_ne!(
                        known_bg,
                        Some(*color),
                        "{what}: redundant background SGR for {color:?} (only changed attributes may be emitted)"
                    );
                    known_bg = Some(*color);
                }
            }
            AnsiEvent::Write { row, col, cell } => {
                writes += 1;
                let idx = (*row as usize - 1) * cols + (*col as usize - 1);
                assert_eq!(
                    known_fg,
                    Some(cell.fg),
                    "{what}: cell {idx} ({row},{col}) written with fg pen {known_fg:?}, expected {:?}; pen must start unknown each encode and track SGR",
                    cell.fg
                );
                assert_eq!(
                    known_bg,
                    Some(cell.bg),
                    "{what}: cell {idx} ({row},{col}) written with bg pen {known_bg:?}, expected {:?}; pen must start unknown each encode and track SGR",
                    cell.bg
                );
            }
            _ => {}
        }
    }
    assert!(
        writes > 0,
        "{what}: synchronized update contained no writes"
    );
}

/// Verify every cursor move is required by a gap between changed cells, and
/// that contiguous cell writes are not interrupted by redundant moves.
fn assert_minimal_cursor(events: &[AnsiEvent], cols: usize, what: &str) {
    let mut pending_move: Option<(u16, u16)> = None;
    let mut prev_written: Option<usize> = None;
    for event in events {
        match event {
            AnsiEvent::Move { row, col } => {
                assert!(
                    pending_move.is_none(),
                    "{what}: consecutive cursor moves without a write between them ({pending_move:?} then ({row},{col}))"
                );
                pending_move = Some((*row, *col));
            }
            AnsiEvent::Write { row, col, .. } => {
                let idx = (*row as usize - 1) * cols + (*col as usize - 1);
                if let Some((move_row, move_col)) = pending_move.take() {
                    assert_eq!(
                        (move_row, move_col),
                        (*row, *col),
                        "{what}: cursor move must target the cell written next"
                    );
                    if let Some(prev) = prev_written {
                        assert_ne!(
                            idx,
                            prev + 1,
                            "{what}: cursor move to ({row},{col}) was redundant; the pen cursor already sat on this contiguous cell"
                        );
                    }
                } else if let Some(prev) = prev_written {
                    assert_eq!(
                        idx,
                        prev + 1,
                        "{what}: jumped from linear cell {prev} to {idx} without a cursor move"
                    );
                }
                prev_written = Some(idx);
            }
            _ => {}
        }
    }
    assert!(
        pending_move.is_none(),
        "{what}: cursor move {pending_move:?} was not followed by a write"
    );
}

// ---------------------------------------------------------------------------
// frame_to_cells
// ---------------------------------------------------------------------------

#[test]
fn half_block_mapping_for_known_3x4_frame() {
    // 3 columns x 4 pixel rows -> 3 x 2 cells.
    let a = rgb(10, 0, 0);
    let b = rgb(20, 30, 40);
    let c = rgb(1, 2, 3);
    let d = rgb(11, 0, 0);
    let f = rgb(4, 5, 6);
    let g = rgb(100, 110, 120);
    let h = rgb(7, 8, 9);
    let i = rgb(200, 0, 0);
    let j = rgb(12, 13, 14);
    let k = rgb(7, 8, 9); // equal to h
    let l = rgb(15, 16, 17);

    // Rows:
    //   a b c
    //   d b f
    //   g h i
    //   j k l
    let pixels = vec![a, b, c, d, b, f, g, h, i, j, k, l];
    let frame = Frame::from_pixels(3, 4, pixels);
    let cells = frame_to_cells(&frame);
    assert_eq!(cells.len(), 3 * 2);

    // Cell row 0: a/d (half block), b/b (full block), c/f (half block).
    assert_eq!(cells[0], Cell::new(TOP, a, d));
    assert_eq!(cells[1], Cell::new(FULL, b, b));
    assert_eq!(cells[2], Cell::new(TOP, c, f));
    // Cell row 1: g/j, h/k (equal), i/l.
    assert_eq!(cells[3], Cell::new(TOP, g, j));
    assert_eq!(cells[4], Cell::new(FULL, h, h));
    assert_eq!(cells[5], Cell::new(TOP, i, l));
}

#[test]
fn half_block_odd_height_pads_missing_bottom_with_black() {
    let top_a = rgb(12, 34, 56);
    let top_b = rgb(200, 10, 20);
    let top_c = rgb(90, 80, 70);
    let mid_a = rgb(1, 2, 3);
    let mid_b = rgb(4, 5, 6);
    let mid_c = rgb(7, 8, 9);

    // Odd height 3: last cell row has real top pixels and an implied black
    // bottom pixel (equal top/bottom collapses to a full black block).
    let frame = Frame::from_pixels(
        3,
        3,
        vec![
            top_a,
            top_b,
            top_c,
            mid_a,
            mid_b,
            mid_c,
            rgb(100, 0, 200),
            Rgb::BLACK,
            rgb(0, 100, 200),
        ],
    );
    let cells = frame_to_cells(&frame);
    assert_eq!(cells.len(), 3 * 2);
    assert_eq!(cells[0], Cell::new(TOP, top_a, mid_a));
    assert_eq!(cells[1], Cell::new(TOP, top_b, mid_b));
    assert_eq!(cells[2], Cell::new(TOP, top_c, mid_c));
    assert_eq!(
        cells[3],
        Cell::new(TOP, rgb(100, 0, 200), Rgb::BLACK),
        "odd-height real top pixel must use black as bottom"
    );
    assert_eq!(
        cells[4],
        Cell::new(FULL, Rgb::BLACK, Rgb::BLACK),
        "odd-height black top pixel equals the padded black bottom"
    );
    assert_eq!(cells[5], Cell::new(TOP, rgb(0, 100, 200), Rgb::BLACK));

    // Height 1 frame is a single cell row padded with black.
    let one_row = Frame::from_pixels(2, 1, vec![rgb(9, 8, 7), Rgb::BLACK]);
    assert_eq!(
        frame_to_cells(&one_row),
        vec![
            Cell::new(TOP, rgb(9, 8, 7), Rgb::BLACK),
            Cell::new(FULL, Rgb::BLACK, Rgb::BLACK),
        ]
    );
}

#[test]
fn frame_to_cells_handles_zero_dimensions() {
    for (w, h) in [(0, 0), (0, 1), (1, 0), (0, 37), (37, 0)] {
        let cells = frame_to_cells(&Frame::new(w, h));
        assert!(
            cells.is_empty(),
            "zero-sized frame {w}x{h} must map to zero cells, got {}",
            cells.len()
        );
    }
    // Non-zero odd height still has ceil(h/2) non-empty cell rows.
    let cells = frame_to_cells(&Frame::new(5, 3));
    assert_eq!(cells.len(), 5 * 2);
}

// ---------------------------------------------------------------------------
// DiffEncoder full redraw and no-op behaviour
// ---------------------------------------------------------------------------

#[test]
fn first_encode_is_a_complete_redraw() {
    let frame = pattern_frame(7, 6); // 7 cols x 3 cell rows
    let cells = frame_to_cells(&frame);
    assert_eq!(cells.len(), 21);
    assert!(cells.iter().any(|c| c.ch == TOP));
    assert!(cells.iter().any(|c| c.ch == FULL));

    let mut screen = AnsiScreen::new(7, 3);
    let mut encoder = DiffEncoder::new(7, 3);
    assert_eq!((encoder.cols(), encoder.rows()), (7, 3));

    let bytes = encoder.encode(&cells);
    assert!(!bytes.is_empty(), "first encode must draw the grid");
    assert_sync_wrapped(&bytes, "first encode");

    feed_ok(&mut screen, &bytes, "first encode");
    assert_eq!(
        screen.cells(),
        cells.as_slice(),
        "emulated screen must reconstruct frame_to_cells exactly"
    );
    assert_eq!(
        screen.unwritten_count(),
        0,
        "first encode must write every cell (full redraw)"
    );
    assert_eq!(written_cells(screen.events()).len(), cells.len());
    assert_sgr_discipline(screen.events(), 7, "first encode");

    // Nothing changed -> zero bytes, and the screen is untouched.
    let second = encoder.encode(&cells);
    assert!(
        second.is_empty(),
        "identical second encode must be empty, got {second:?}"
    );
    feed_ok(&mut screen, &second, "no-op encode");
    assert_eq!(screen.cells(), cells.as_slice());
    assert!(
        encoder.render(&frame).is_empty(),
        "identical render must be empty"
    );
    assert!(
        screen.events().is_empty(),
        "feeding empty bytes must not record events"
    );
}

#[test]
fn first_encode_writes_every_cell_even_when_blank() {
    let cols = 4usize;
    let rows = 2usize;
    let cells = vec![Cell::blank(Rgb::BLACK); cols * rows];
    let mut encoder = DiffEncoder::new(cols as u16, rows as u16);
    let bytes = encoder.encode(&cells);
    assert!(
        !bytes.is_empty(),
        "first encode of blank grid is still a full redraw"
    );
    assert_sync_wrapped(&bytes, "blank full redraw");

    let mut screen = AnsiScreen::new(cols, rows);
    feed_ok(&mut screen, &bytes, "blank full redraw");
    assert_eq!(screen.cells(), cells.as_slice());
    assert_eq!(screen.unwritten_count(), 0);
    assert_eq!(written_cells(screen.events()).len(), cells.len());
    assert_sgr_discipline(screen.events(), cols, "blank full redraw");
}

#[test]
fn render_from_fresh_encoder_matches_encode_of_frame_to_cells() {
    let frame = pattern_frame(6, 5); // 6 cols x 3 cell rows (odd height)
    let cells = frame_to_cells(&frame);

    let mut by_encode = DiffEncoder::new(6, 3);
    let bytes_encode = by_encode.encode(&cells);
    let mut by_render = DiffEncoder::new(6, 3);
    let bytes_render = by_render.render(&frame);

    assert!(!bytes_encode.is_empty());
    assert!(!bytes_render.is_empty());
    assert_sync_wrapped(&bytes_render, "render first frame");

    let mut screen_encode = AnsiScreen::new(6, 3);
    feed_ok(&mut screen_encode, &bytes_encode, "encode first frame");
    let mut screen_render = AnsiScreen::new(6, 3);
    feed_ok(&mut screen_render, &bytes_render, "render first frame");

    assert_eq!(screen_encode.cells(), cells.as_slice());
    assert_eq!(screen_render.cells(), cells.as_slice());
    assert_eq!(screen_encode.cells(), screen_render.cells());
    assert_sgr_discipline(screen_render.events(), 6, "render first frame");
    assert!(by_render.render(&frame).is_empty());
}

#[test]
fn reusable_buffer_encoder_apis_match_legacy_bytes() {
    let frame = pattern_frame(7, 6); // 7 cols x 3 cell rows
    let legacy_cells = frame_to_cells(&frame);

    // frame_to_cells_into fills and reuses its output allocation.
    let mut cells = Vec::new();
    frame_to_cells_into(&frame, &mut cells);
    assert_eq!(cells, legacy_cells);
    let cells_cap = cells.capacity();
    assert!(cells_cap >= legacy_cells.len());
    frame_to_cells_into(&frame, &mut cells);
    assert_eq!(cells, legacy_cells);
    assert_eq!(
        cells.capacity(),
        cells_cap,
        "frame_to_cells_into must reuse its allocation"
    );

    let mut ref_enc = DiffEncoder::new(7, 3);
    let mut into_enc = DiffEncoder::new(7, 3);
    let mut swap_enc = DiffEncoder::new(7, 3);
    let mut out: Vec<u8> = Vec::new();
    let mut screen = AnsiScreen::new(7, 3);

    // Full redraw via encode_into matches legacy encode byte-for-byte.
    let full_ref = ref_enc.encode(&legacy_cells);
    assert!(into_enc.encode_into(&legacy_cells, &mut out));
    assert_eq!(out, full_ref, "encode_into full redraw differs from encode");
    feed_ok(&mut screen, &out, "encode_into full redraw");
    assert_eq!(screen.cells(), legacy_cells.as_slice());
    let out_cap = out.capacity();

    // Incremental change matches too, emulates cleanly, and reuses capacity.
    let mut changed_cells = legacy_cells.clone();
    changed_cells[10] = Cell::new('▀', rgb(1, 2, 3), rgb(4, 5, 6));
    let diff_ref = ref_enc.encode(&changed_cells);
    assert!(!diff_ref.is_empty());
    assert!(into_enc.encode_into(&changed_cells, &mut out));
    assert_eq!(out, diff_ref, "encode_into diff differs from encode");
    assert_eq!(
        out.capacity(),
        out_cap,
        "encode_into must reuse byte capacity"
    );
    feed_ok(&mut screen, &out, "encode_into diff");
    assert_eq!(screen.cells(), changed_cells.as_slice());

    // Unchanged: returns false, clears any stale bytes, keeps capacity.
    out.extend_from_slice(b"stale");
    assert!(!into_enc.encode_into(&changed_cells, &mut out));
    assert!(out.is_empty());
    assert_eq!(out.capacity(), out_cap);

    // encode_swap: same bytes and the documented previous-grid swap.
    let mut swap_ref = DiffEncoder::new(7, 3);
    let mut swap_cells = legacy_cells.clone();
    let mut swap_out: Vec<u8> = Vec::new();
    let swap_first = swap_ref.encode(&legacy_cells);
    assert!(swap_enc.encode_swap(&mut swap_cells, &mut swap_out));
    assert_eq!(swap_out, swap_first);
    assert!(
        swap_cells.is_empty(),
        "first swap leaves the previous empty grid in cells"
    );
    let mut swap_screen = AnsiScreen::new(7, 3);
    feed_ok(&mut swap_screen, &swap_out, "encode_swap full redraw");
    assert_eq!(swap_screen.cells(), legacy_cells.as_slice());

    let swap_second = swap_ref.encode(&changed_cells);
    swap_cells = changed_cells.clone(); // compose overwrites the scratch grid each frame
    assert!(swap_enc.encode_swap(&mut swap_cells, &mut swap_out));
    assert_eq!(swap_out, swap_second);
    assert_eq!(
        swap_cells, legacy_cells,
        "after a diff swap, cells holds the previous grid"
    );
    feed_ok(&mut swap_screen, &swap_out, "encode_swap diff");
    assert_eq!(swap_screen.cells(), changed_cells.as_slice());

    // Unchanged swap emits nothing, clears out, and swaps identical grids.
    swap_cells = changed_cells.clone();
    swap_out.extend_from_slice(b"stale");
    assert!(!swap_enc.encode_swap(&mut swap_cells, &mut swap_out));
    assert!(swap_out.is_empty());
    assert_eq!(swap_cells, changed_cells);

    // Zero-sized frames clear reusable cell buffers without losing capacity.
    frame_to_cells_into(&Frame::new(0, 11), &mut cells);
    assert!(cells.is_empty());
    assert!(cells.capacity() >= cells_cap);
}

// ---------------------------------------------------------------------------
// Incremental diffs
// ---------------------------------------------------------------------------

#[test]
fn single_pixel_changes_emit_only_the_affected_cell() {
    let cols = 9usize;
    let rows = 3usize;
    let mut frame = pattern_frame(cols as u32, (rows * 2) as u32);
    let initial_cells = frame_to_cells(&frame);

    let mut encoder = DiffEncoder::new(cols as u16, rows as u16);
    let mut screen = AnsiScreen::new(cols, rows);
    let first = encoder.encode(&initial_cells);
    assert!(!first.is_empty());
    feed_ok(&mut screen, &first, "initial full render");
    assert_eq!(screen.cells(), initial_cells.as_slice());

    // Change 1: top pixel of cell (row 1, col 4). It originally had equal
    // top/bottom (`█`); after the edit it becomes `▀` with a new fg.
    let (cx, cy) = (4usize, 1usize);
    let old_top = frame.pixel(cx as u32, (cy * 2) as u32);
    let old_bottom = frame.pixel(cx as u32, (cy * 2 + 1) as u32);
    assert_eq!(
        old_top, old_bottom,
        "test setup: chosen cell starts as full block"
    );
    let new_top = distinct_rgb(&[old_top, old_bottom]);
    frame.set_pixel(cx as u32, (cy * 2) as u32, new_top);

    let cells_after_top = frame_to_cells(&frame);
    let bytes = encoder.render(&frame);
    assert!(!bytes.is_empty(), "single-pixel change must emit an update");
    assert_sync_wrapped(&bytes, "top-pixel change");
    feed_ok(&mut screen, &bytes, "top-pixel change");

    assert_eq!(
        screen.cells(),
        cells_after_top.as_slice(),
        "single-pixel update must bring the emulated screen to the exact new grid"
    );
    let writes = written_cells(screen.events());
    assert_eq!(
        writes.len(),
        1,
        "only the changed cell may be written, got {writes:?}"
    );
    assert_eq!(
        (writes[0].0, writes[0].1),
        ((cy + 1) as u16, (cx + 1) as u16),
        "written cells use (row, col) 1-based coordinates"
    );
    assert_eq!(writes[0].2, cells_after_top[cy * cols + cx]);
    assert_eq!(writes[0].2.ch, TOP);
    let move_list = moves(screen.events());
    assert_eq!(
        move_list,
        vec![((cy + 1) as u16, (cx + 1) as u16)],
        "a single changed cell needs exactly one cursor move to it"
    );
    assert_minimal_cursor(screen.events(), cols, "top-pixel change");
    assert_sgr_discipline(screen.events(), cols, "top-pixel change");
    assert!(
        encoder.render(&frame).is_empty(),
        "re-rendering unchanged frame must be empty"
    );

    // Change 2: bottom pixel of cell (0, 0), the first cell of the grid. The
    // encoder must still position the cursor instead of assuming it is at 1;1.
    let old_top0 = frame.pixel(0, 0);
    let old_bottom0 = frame.pixel(0, 1);
    assert_ne!(
        old_top0, old_bottom0,
        "test setup: chosen cell starts as half block"
    );
    let new_bottom0 = distinct_rgb(&[old_top0, old_bottom0]);
    frame.set_pixel(0, 1, new_bottom0);

    let cells_after_bottom = frame_to_cells(&frame);
    let bytes2 = encoder.render(&frame);
    assert!(!bytes2.is_empty());
    assert_sync_wrapped(&bytes2, "bottom-pixel change");
    feed_ok(&mut screen, &bytes2, "bottom-pixel change");

    assert_eq!(screen.cells(), cells_after_bottom.as_slice());
    let writes2 = written_cells(screen.events());
    assert_eq!(writes2.len(), 1, "only cell (1,1) changed, got {writes2:?}");
    assert_eq!((writes2[0].0, writes2[0].1), (1, 1));
    assert_eq!(writes2[0].2, cells_after_bottom[0]);
    assert_eq!(writes2[0].2.ch, TOP);
    assert_eq!(writes2[0].2.bg, new_bottom0);
    assert_eq!(
        moves(screen.events()),
        vec![(1, 1)],
        "even a change at cell (1,1) needs an explicit cursor move after a previous encode"
    );
    assert_minimal_cursor(screen.events(), cols, "bottom-pixel change");
    assert_sgr_discipline(screen.events(), cols, "bottom-pixel change");
}

#[test]
fn separate_cell_changes_emit_moves_only_for_gaps() {
    let cols = 10usize;
    let rows = 4usize;
    let mut frame = pattern_frame(cols as u32, (rows * 2) as u32);
    let initial_cells = frame_to_cells(&frame);

    let mut encoder = DiffEncoder::new(cols as u16, rows as u16);
    let mut screen = AnsiScreen::new(cols, rows);
    let first = encoder.encode(&initial_cells);
    feed_ok(&mut screen, &first, "initial full render");
    assert_eq!(screen.cells(), initial_cells.as_slice());

    // Changed cells as (col, cell_row): one contiguous pair and two isolated
    // cells on another row -> three runs -> three cursor moves.
    let changed = [(1usize, 0usize), (2, 0), (6, 0), (3, 2)];
    for &(x, cy) in &changed {
        let old = frame.pixel(x as u32, (cy * 2) as u32);
        let new = distinct_rgb(&[old, frame.pixel(x as u32, (cy * 2 + 1) as u32)]);
        frame.set_pixel(x as u32, (cy * 2) as u32, new);
    }
    let new_cells = frame_to_cells(&frame);
    for &(x, cy) in &changed {
        let idx = cy * cols + x;
        assert_ne!(
            initial_cells[idx], new_cells[idx],
            "test setup: cell ({x},{cy}) should have changed"
        );
    }
    let changed_indices: Vec<usize> = changed.iter().map(|&(x, cy)| cy * cols + x).collect();

    let bytes = encoder.encode(&new_cells);
    assert!(!bytes.is_empty());
    assert_sync_wrapped(&bytes, "separate changes");
    feed_ok(&mut screen, &bytes, "separate changes");

    assert_eq!(screen.cells(), new_cells.as_slice());

    let writes = written_cells(screen.events());
    let write_indices: Vec<usize> = writes
        .iter()
        .map(|(row, col, _)| (*row as usize - 1) * cols + (*col as usize - 1))
        .collect();
    assert_eq!(
        writes.len(),
        changed.len(),
        "only the four changed cells may be written"
    );
    let mut sorted_writes = write_indices.clone();
    sorted_writes.sort_unstable();
    let mut sorted_changed = changed_indices.clone();
    sorted_changed.sort_unstable();
    assert_eq!(
        sorted_writes, sorted_changed,
        "writes must target exactly the changed cells"
    );

    let move_list = moves(screen.events());
    // Run starts in row-major order: (0,1), (0,6), (2,3). Traversal order is
    // free as long as exactly these run starts are targeted once.
    let expected_moves = vec![(1, 2), (1, 7), (3, 4)];
    let mut got_moves = move_list.clone();
    got_moves.sort_unstable();
    let mut want_moves = expected_moves;
    want_moves.sort_unstable();
    assert_eq!(
        got_moves, want_moves,
        "separate changes need moves only to the starts of changed runs (got {move_list:?})"
    );
    assert_eq!(move_list.len(), 3, "no extra cursor moves allowed on gaps");

    assert_minimal_cursor(screen.events(), cols, "separate changes");
    assert_sgr_discipline(screen.events(), cols, "separate changes");
    assert!(encoder.encode(&new_cells).is_empty());
}

#[test]
fn sgr_only_emits_changed_colour_attributes() {
    // Adjacent cells deliberately share fg or bg so the encoder must not
    // repeat unchanged attributes.
    let red = rgb(200, 10, 20);
    let green = rgb(10, 200, 30);
    let blue = rgb(20, 30, 200);
    let yellow = rgb(240, 220, 20);
    let magenta = rgb(230, 20, 200);
    let cells = vec![
        Cell::new(TOP, red, Rgb::BLACK),
        Cell::new(TOP, red, green),
        Cell::new(TOP, blue, green),
        Cell::new(FULL, yellow, yellow),
    ];
    let cols = 4usize;
    let rows = 1usize;

    let mut encoder = DiffEncoder::new(cols as u16, rows as u16);
    let mut screen = AnsiScreen::new(cols, rows);
    let first = encoder.encode(&cells);
    assert!(!first.is_empty());
    assert_sync_wrapped(&first, "sgr full grid");
    feed_ok(&mut screen, &first, "sgr full grid");
    assert_eq!(screen.cells(), cells.as_slice());
    assert_sgr_discipline(screen.events(), cols, "sgr full grid");

    // Second update changes only one cell's background. The encoder's pen
    // starts unknown, so it must re-establish fg as well as the new bg.
    let mut next = cells.clone();
    next[1].bg = magenta;
    let bytes = encoder.encode(&next);
    assert!(!bytes.is_empty());
    assert_sync_wrapped(&bytes, "sgr incremental");
    feed_ok(&mut screen, &bytes, "sgr incremental");
    assert_eq!(screen.cells(), next.as_slice());
    assert_sgr_discipline(screen.events(), cols, "sgr incremental");
    let writes = written_cells(screen.events());
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0],
        (1, 2, next[1]),
        "only cell at row 1, column 2 should be rewritten"
    );
    assert!(encoder.encode(&next).is_empty());
}

// ---------------------------------------------------------------------------
// Resize, reset, cleared dimensions and panics
// ---------------------------------------------------------------------------

#[test]
fn resize_and_reset_force_full_redraws_including_empty_dimensions() {
    let frame_a = pattern_frame(6, 4); // 6 cols x 2 rows
    let cells_a = frame_to_cells(&frame_a);
    let mut encoder = DiffEncoder::new(6, 2);
    let mut screen = AnsiScreen::new(6, 2);
    let first = encoder.encode(&cells_a);
    feed_ok(&mut screen, &first, "initial 6x2");
    assert_eq!(screen.cells(), cells_a.as_slice());

    // resize with the same dimensions still forgets the previous image.
    assert!(encoder.encode(&cells_a).is_empty());
    encoder.resize(6, 2);
    assert_eq!((encoder.cols(), encoder.rows()), (6, 2));
    let after_same_resize = encoder.encode(&cells_a);
    assert!(
        !after_same_resize.is_empty(),
        "resize must force a full redraw"
    );
    assert_sync_wrapped(&after_same_resize, "resize same dims");
    let mut fresh_screen = AnsiScreen::new(6, 2);
    feed_ok(&mut fresh_screen, &after_same_resize, "resize same dims");
    assert_eq!(fresh_screen.cells(), cells_a.as_slice());
    assert_eq!(fresh_screen.unwritten_count(), 0);
    assert_eq!(written_cells(fresh_screen.events()).len(), cells_a.len());

    // reset keeps dimensions but forces another full redraw.
    assert!(encoder.encode(&cells_a).is_empty());
    encoder.reset();
    assert_eq!((encoder.cols(), encoder.rows()), (6, 2));
    let after_reset = encoder.encode(&cells_a);
    assert!(!after_reset.is_empty(), "reset must force a full redraw");
    assert_sync_wrapped(&after_reset, "reset");
    let mut reset_screen = AnsiScreen::new(6, 2);
    feed_ok(&mut reset_screen, &after_reset, "reset");
    assert_eq!(reset_screen.cells(), cells_a.as_slice());
    assert_eq!(written_cells(reset_screen.events()).len(), cells_a.len());
    assert!(encoder.encode(&cells_a).is_empty());

    // resize smaller via `render` (3x4 frame -> 3x2 cell grid).
    let frame_small = pattern_frame(3, 4);
    let cells_small = frame_to_cells(&frame_small);
    encoder.resize(3, 2);
    assert_eq!((encoder.cols(), encoder.rows()), (3, 2));
    let small_bytes = encoder.render(&frame_small);
    assert!(
        !small_bytes.is_empty(),
        "resize to smaller grid must redraw"
    );
    assert_sync_wrapped(&small_bytes, "smaller resize");
    let mut small_screen = AnsiScreen::new(3, 2);
    feed_ok(&mut small_screen, &small_bytes, "smaller resize");
    assert_eq!(small_screen.cells(), cells_small.as_slice());
    assert_eq!(small_screen.unwritten_count(), 0);
    assert_eq!(written_cells(small_screen.events()).len(), 6);
    assert!(encoder.render(&frame_small).is_empty());

    // resize larger automatically via `render` (5x5 frame -> 5x3 cell grid).
    let frame_odd = pattern_frame(5, 5);
    let cells_odd = frame_to_cells(&frame_odd);
    let odd_bytes = encoder.render(&frame_odd);
    assert!(
        !odd_bytes.is_empty(),
        "different frame dims must force full redraw"
    );
    assert_eq!((encoder.cols(), encoder.rows()), (5, 3));
    assert_sync_wrapped(&odd_bytes, "auto resize via render");
    let mut odd_screen = AnsiScreen::new(5, 3);
    feed_ok(&mut odd_screen, &odd_bytes, "auto resize via render");
    assert_eq!(odd_screen.cells(), cells_odd.as_slice());
    assert_eq!(odd_screen.unwritten_count(), 0);
    assert_eq!(written_cells(odd_screen.events()).len(), cells_odd.len());
    assert!(encoder.render(&frame_odd).is_empty());

    // Cleared dimensions: nothing to display -> nothing to send.
    encoder.resize(0, 0);
    assert_eq!((encoder.cols(), encoder.rows()), (0, 0));
    assert!(
        encoder.encode(&[]).is_empty(),
        "zero-cell grid has nothing changed to emit"
    );
    assert!(encoder.render(&Frame::new(0, 0)).is_empty());

    encoder.resize(0, 5);
    assert_eq!((encoder.cols(), encoder.rows()), (0, 5));
    assert!(encoder.encode(&[]).is_empty());
    assert!(
        encoder.render(&Frame::new(0, 11)).is_empty(),
        "0-column frame yields an empty cell grid"
    );
    // A frame with an empty cell grid is represented with zero columns or
    // zero rows; the exact other dimension is not observable (zero cells).
    assert!(
        encoder.cols() == 0 || encoder.rows() == 0,
        "rendering a 0-pixel-wide frame must leave an empty grid, got {}x{}",
        encoder.cols(),
        encoder.rows()
    );

    // Frame with zero height but non-zero width has zero cell rows.
    assert!(encoder.render(&Frame::new(5, 0)).is_empty());
    assert!(
        encoder.cols() == 0 || encoder.rows() == 0,
        "rendering a 0-pixel-high frame must leave an empty grid, got {}x{}",
        encoder.cols(),
        encoder.rows()
    );
    assert!(encoder.encode(&[]).is_empty());

    // Explicit cleared dimensions preserve the requested shape and emit nothing.
    encoder.resize(5, 0);
    assert_eq!((encoder.cols(), encoder.rows()), (5, 0));
    assert!(encoder.encode(&[]).is_empty());
    encoder.resize(0, 6);
    assert_eq!((encoder.cols(), encoder.rows()), (0, 6));
    assert!(encoder.encode(&[]).is_empty());

    // Back to a non-empty grid: full redraw again.
    encoder.resize(3, 2);
    let back_bytes = encoder.encode(&cells_small);
    assert!(
        !back_bytes.is_empty(),
        "returning from cleared dimensions must redraw"
    );
    let mut back_screen = AnsiScreen::new(3, 2);
    feed_ok(&mut back_screen, &back_bytes, "back from empty dims");
    assert_eq!(back_screen.cells(), cells_small.as_slice());
    assert_eq!(back_screen.unwritten_count(), 0);
}

#[test]
fn encode_panics_on_wrong_cell_count() {
    let blank = Cell::blank(Rgb::BLACK);
    for bad in [Vec::new(), vec![blank; 3], vec![blank; 5], vec![blank; 17]] {
        let mut encoder = DiffEncoder::new(2, 2); // expects 4 cells
        let count = bad.len();
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| encoder.encode(&bad)));
        assert!(
            result.is_err(),
            "encode on a 2x2 grid must panic for a {count}-cell slice"
        );
    }

    // Empty zero-sized grids accept only the empty slice.
    let mut empty_enc = DiffEncoder::new(0, 3);
    assert!(empty_enc.encode(&[]).is_empty());
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| empty_enc.encode(&[blank])));
    assert!(
        result.is_err(),
        "zero-cell grid must reject a non-empty slice"
    );
}

// ---------------------------------------------------------------------------
// Emulator strictness (so encoder tests cannot pass vacuously)
// ---------------------------------------------------------------------------

#[test]
fn ansi_emulator_accepts_valid_output_and_rejects_malformed_output() {
    // Minimal valid wrapped update: move, combined 24-bit SGR, two glyphs.
    let valid = b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\x1b[38;2;7;8;9m\xe2\x96\x88\x1b[?2026l";
    let mut screen = AnsiScreen::new(2, 1);
    screen
        .feed(valid)
        .expect("valid wrapped ANSI must be accepted");
    assert_eq!(
        screen.cells(),
        &[
            Cell::new(TOP, rgb(1, 2, 3), rgb(4, 5, 6)),
            Cell::new(FULL, rgb(7, 8, 9), rgb(4, 5, 6)),
        ]
    );
    assert_eq!(screen.unwritten_count(), 0);

    let malformed: &[(&str, &[u8])] = &[
        (
            "missing sync begin",
            b"\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "missing sync end",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80",
        ),
        (
            "trailing bytes after sync end",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\x1b[?2026lX",
        ),
        ("empty wrapped update", b"\x1b[?2026h\x1b[?2026l"),
        (
            "unsupported CSI clear-screen",
            b"\x1b[?2026h\x1b[2J\x1b[?2026l",
        ),
        (
            "unsupported 16-colour SGR",
            b"\x1b[?2026h\x1b[1;1H\x1b[31m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "incomplete 24-bit SGR",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "glyph before fg/bg established",
            b"\x1b[?2026h\x1b[1;1H\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "only fg established",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "cursor row out of bounds",
            b"\x1b[?2026h\x1b[2;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "cursor column zero",
            b"\x1b[?2026h\x1b[1;0H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "write past bottom-right cell",
            b"\x1b[?2026h\x1b[1;2H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\xe2\x96\x80\x1b[?2026l",
        ),
        (
            "raw newline outside glyph write",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xe2\x96\x80\n\x1b[?2026l",
        ),
        (
            "invalid UTF-8 glyph",
            b"\x1b[?2026h\x1b[1;1H\x1b[38;2;1;2;3;48;2;4;5;6m\xff\x1b[?2026l",
        ),
        (
            "unsupported escape outside CSI",
            b"\x1b[?2026h\x1b7\x1b[?2026l",
        ),
        (
            "cursor move outside sync",
            b"\x1b[1;1H\x1b[?2026h\x1b[?2026l",
        ),
    ];
    for (what, bytes) in malformed {
        let mut s = AnsiScreen::new(2, 1);
        let result = s.feed(bytes);
        assert!(
            result.is_err(),
            "emulator must reject malformed input ({what}): {bytes:?}"
        );
        assert_eq!(
            s.unwritten_count(),
            2,
            "failed feed must leave screen untouched ({what})"
        );
    }
}
