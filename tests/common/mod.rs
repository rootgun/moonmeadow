//! Shared test helpers: isolated temp directories, an honest PNG decoder and a
//! strict ANSI screen emulator for the differential encoder tests.

#![allow(dead_code)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use moonmeadow::Rgb;
use moonmeadow::term::Cell;

// ---------------------------------------------------------------------------
// Temporary directories
// ---------------------------------------------------------------------------

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A unique temporary directory that is removed (best effort) on drop.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(name: &str) -> Self {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = std::env::temp_dir().join(format!("moonmeadow-test-{pid}-{counter}-{safe}"));
        // A stale directory can only exist after PID reuse; clear it so tests
        // never observe leftovers from an earlier run.
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path)
            .unwrap_or_else(|e| panic!("failed to create temp dir {}: {e}", path.display()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.path.join(relative)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// ---------------------------------------------------------------------------
// PNG helpers
// ---------------------------------------------------------------------------

/// Raw fields from the PNG IHDR chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngHeader {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    /// PNG colour type: 0 = gray, 2 = RGB, 3 = palette, 4 = gray+alpha, 6 = RGBA.
    pub color_type: u8,
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Parse the IHDR chunk directly so tests can insist on RGB8 rather than a
/// decoder's normalised output.
pub fn png_header(bytes: &[u8]) -> Result<PngHeader, String> {
    if bytes.len() < 33 {
        return Err(format!(
            "PNG too short ({} bytes, need at least 33 for signature + IHDR)",
            bytes.len()
        ));
    }
    if bytes[..8] != PNG_SIGNATURE {
        return Err(format!("bad PNG signature: {:02x?}", &bytes[..8]));
    }
    if &bytes[12..16] != b"IHDR" {
        return Err(format!("first PNG chunk is not IHDR: {:?}", &bytes[12..16]));
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    let bit_depth = bytes[24];
    let color_type = bytes[25];
    let compression = bytes[26];
    let filter = bytes[27];
    let interlace = bytes[28];
    if compression != 0 || filter != 0 || interlace > 1 {
        return Err(format!(
            "unsupported IHDR method fields: compression={compression}, filter={filter}, interlace={interlace}"
        ));
    }
    if width == 0 || height == 0 {
        return Err(format!("PNG has zero dimension: {width}x{height}"));
    }
    Ok(PngHeader {
        width,
        height,
        bit_depth,
        color_type,
    })
}

/// Decode an RGB8 or RGBA8 PNG into `(width, height, row-major RGB pixels)`.
///
/// Alpha is dropped for RGBA input. Grayscale and other colour types are
/// rejected so tests cannot accidentally accept a format the CLI does not
/// promise.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<[u8; 3]>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG header error: {e}"))?;
    let buffer_len = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG image is too large to decode".to_string())?;
    let mut buf = vec![0u8; buffer_len];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG decode error: {e}"))?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!("expected 8-bit PNG, got {:?}", info.bit_depth));
    }
    let width = info.width;
    let height = info.height;
    let data = &buf[..info.buffer_size()];
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("PNG dimensions overflow: {width}x{height}"))?;
    let pixels = match info.color_type {
        png::ColorType::Rgb => {
            if data.len() != pixel_count * 3 {
                return Err(format!(
                    "RGB PNG payload size mismatch: {} bytes for {pixel_count} pixels",
                    data.len()
                ));
            }
            data.as_chunks::<3>().0.to_vec()
        }
        png::ColorType::Rgba => {
            if data.len() != pixel_count * 4 {
                return Err(format!(
                    "RGBA PNG payload size mismatch: {} bytes for {pixel_count} pixels",
                    data.len()
                ));
            }
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|px| [px[0], px[1], px[2]])
                .collect()
        }
        other => {
            return Err(format!(
                "unsupported PNG colour type {other:?} (expected RGB8 or RGBA8)"
            ));
        }
    };
    Ok((width, height, pixels))
}

pub fn decode_png_file(path: &Path) -> Result<(u32, u32, Vec<[u8; 3]>), String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    decode_png(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Strict ANSI screen emulator
// ---------------------------------------------------------------------------

/// One parsed output operation. Positions are 1-based, matching the wire
/// format (`ESC[row;colH`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnsiEvent {
    SyncBegin,
    SyncEnd,
    Move {
        row: u16,
        col: u16,
    },
    Sgr {
        fg: Option<Rgb>,
        bg: Option<Rgb>,
        reset: bool,
    },
    Write {
        row: u16,
        col: u16,
        cell: Cell,
    },
}

/// A strict terminal model for the subset of ANSI emitted by `DiffEncoder`.
///
/// Every non-empty `feed` must be exactly one synchronized update, all cursor
/// positions must be in bounds, 24-bit SGR must establish both colours before a
/// glyph is written, and unsupported or malformed sequences are errors. State
/// (cells, cursor and pen) persists across feeds, mirroring a real terminal.
#[derive(Clone, Debug)]
pub struct AnsiScreen {
    cols: usize,
    rows: usize,
    cells: Vec<Cell>,
    written: Vec<bool>,
    /// Linear row-major cursor position; may equal `cells.len()` after writing
    /// the bottom-right cell.
    cursor: usize,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    events: Vec<AnsiEvent>,
}

impl AnsiScreen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let total = cols
            .checked_mul(rows)
            .expect("ANSI screen dimensions overflow usize");
        Self {
            cols,
            rows,
            cells: vec![Cell::blank(Rgb::BLACK); total],
            written: vec![false; total],
            cursor: 0,
            fg: None,
            bg: None,
            events: Vec::new(),
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn cell(&self, col: usize, row: usize) -> &Cell {
        assert!(col < self.cols, "col {col} outside {}", self.cols);
        assert!(row < self.rows, "row {row} outside {}", self.rows);
        &self.cells[row * self.cols + col]
    }

    /// Which cells have been written at least once.
    pub fn written(&self) -> &[bool] {
        &self.written
    }

    pub fn unwritten_count(&self) -> usize {
        self.written.iter().filter(|w| !**w).count()
    }

    /// Events from the most recent `feed` call.
    pub fn events(&self) -> &[AnsiEvent] {
        &self.events
    }

    pub fn cursor_linear(&self) -> usize {
        self.cursor
    }

    pub fn pen(&self) -> (Option<Rgb>, Option<Rgb>) {
        (self.fg, self.bg)
    }

    /// Feed one encoded update. Empty input is a no-op. Parsing is
    /// transactional: on error the screen is left untouched.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.events.clear();
        if bytes.is_empty() {
            return Ok(());
        }

        let mut events = Vec::new();
        let mut cells = self.cells.clone();
        let mut written = self.written.clone();
        let mut cursor = self.cursor;
        let mut fg = self.fg;
        let mut bg = self.bg;

        let mut pos = 0usize;
        let mut in_sync = false;
        let mut saw_begin = false;
        let mut saw_end = false;

        while pos < bytes.len() {
            if bytes[pos] != 0x1b {
                if !in_sync {
                    return Err(format!(
                        "byte 0x{:02x} at offset {pos} outside synchronized update",
                        bytes[pos]
                    ));
                }
                let ch = decode_glyph(bytes, pos)?;
                pos += ch.len_utf8();
                if ch.is_control() {
                    return Err(format!(
                        "control character U+{:04X} written as glyph at offset {}",
                        ch as u32,
                        pos - ch.len_utf8()
                    ));
                }
                if cursor >= cells.len() {
                    return Err(format!(
                        "glyph {ch:?} written past end of {}x{} screen (cursor {cursor})",
                        self.cols, self.rows
                    ));
                }
                let (Some(f), Some(b)) = (fg, bg) else {
                    return Err(format!(
                        "glyph {ch:?} written before both fg and bg were established (fg={fg:?}, bg={bg:?})"
                    ));
                };
                let idx = cursor;
                let row = idx / self.cols;
                let col = idx % self.cols;
                let cell = Cell::new(ch, f, b);
                cells[idx] = cell;
                written[idx] = true;
                events.push(AnsiEvent::Write {
                    row: (row + 1) as u16,
                    col: (col + 1) as u16,
                    cell,
                });
                cursor = idx + 1;
                continue;
            }

            // Escape sequence.
            if pos + 1 >= bytes.len() || bytes[pos + 1] != b'[' {
                return Err(format!(
                    "unsupported or truncated escape sequence at offset {pos}: {:?}",
                    &bytes[pos..bytes.len().min(pos + 6)]
                ));
            }
            let param_start = pos + 2;
            let mut end = param_start;
            while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                end += 1;
            }
            if end >= bytes.len() {
                return Err(format!(
                    "unterminated CSI sequence starting at offset {pos}"
                ));
            }
            let final_byte = bytes[end];
            let params = &bytes[param_start..end];
            let seq_end = end + 1;

            match final_byte {
                b'h' | b'l' => {
                    if params != b"?2026" {
                        return Err(format!(
                            "unsupported mode sequence at offset {pos}: ESC[{}{}",
                            String::from_utf8_lossy(params),
                            final_byte as char
                        ));
                    }
                    if final_byte == b'h' {
                        if in_sync {
                            return Err("nested synchronized update begin".to_string());
                        }
                        if saw_end {
                            return Err("bytes after synchronized update end".to_string());
                        }
                        in_sync = true;
                        saw_begin = true;
                        events.push(AnsiEvent::SyncBegin);
                    } else {
                        if !in_sync {
                            return Err("synchronized update end without begin".to_string());
                        }
                        in_sync = false;
                        saw_end = true;
                        events.push(AnsiEvent::SyncEnd);
                        if seq_end != bytes.len() {
                            return Err(format!(
                                "{} trailing byte(s) after synchronized update end",
                                bytes.len() - seq_end
                            ));
                        }
                    }
                }
                b'H' => {
                    if !in_sync {
                        return Err("cursor move outside synchronized update".to_string());
                    }
                    let (row, col) = parse_cursor_position(params, pos)?;
                    if row == 0 || row > self.rows || col == 0 || col > self.cols {
                        return Err(format!(
                            "cursor position {row};{col} outside {}x{} screen",
                            self.cols, self.rows
                        ));
                    }
                    cursor = (row - 1) * self.cols + (col - 1);
                    events.push(AnsiEvent::Move {
                        row: row as u16,
                        col: col as u16,
                    });
                }
                b'm' => {
                    if !in_sync {
                        return Err("SGR sequence outside synchronized update".to_string());
                    }
                    let (set_fg, set_bg, reset) = parse_sgr(params, &mut fg, &mut bg, pos)?;
                    events.push(AnsiEvent::Sgr {
                        fg: set_fg,
                        bg: set_bg,
                        reset,
                    });
                }
                other => {
                    return Err(format!(
                        "unsupported CSI final byte 0x{other:02x} at offset {pos} (params {:?})",
                        String::from_utf8_lossy(params)
                    ));
                }
            }
            pos = seq_end;
        }

        if in_sync {
            return Err("unterminated synchronized update (missing ESC[?2026l)".to_string());
        }
        if !saw_begin || !saw_end {
            return Err(
                "non-empty output is not wrapped in synchronized update markers".to_string(),
            );
        }
        // Explicitly reject empty wrapped output too: an encode with no visible
        // operations should have returned an empty Vec, not marker bytes.
        if events
            .iter()
            .all(|e| matches!(e, AnsiEvent::SyncBegin | AnsiEvent::SyncEnd))
        {
            return Err("synchronized update contains no cursor/SGR/glyph operations".to_string());
        }

        self.cells = cells;
        self.written = written;
        self.cursor = cursor;
        self.fg = fg;
        self.bg = bg;
        self.events = events;
        Ok(())
    }
}

fn decode_glyph(bytes: &[u8], pos: usize) -> Result<char, String> {
    let first = bytes[pos];
    let width = match first {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => {
            return Err(format!(
                "invalid UTF-8 lead byte 0x{first:02x} at offset {pos}"
            ));
        }
    };
    if pos + width > bytes.len() {
        return Err(format!(
            "truncated UTF-8 glyph at offset {pos} (lead byte 0x{first:02x} needs {width} bytes)"
        ));
    }
    let slice = &bytes[pos..pos + width];
    let text = std::str::from_utf8(slice)
        .map_err(|e| format!("invalid UTF-8 glyph at offset {pos}: {e}"))?;
    let mut chars = text.chars();
    let ch = chars
        .next()
        .ok_or_else(|| format!("empty UTF-8 glyph at offset {pos}"))?;
    if chars.next().is_some() {
        return Err(format!(
            "glyph at offset {pos} decoded to more than one scalar value"
        ));
    }
    Ok(ch)
}

fn parse_decimal_u32(token: &[u8], what: &str, offset: usize) -> Result<u32, String> {
    if token.is_empty() || !token.iter().all(u8::is_ascii_digit) {
        return Err(format!(
            "non-decimal {what} parameter {:?} at offset {offset}",
            String::from_utf8_lossy(token)
        ));
    }
    let text = std::str::from_utf8(token).unwrap();
    text.parse::<u32>()
        .map_err(|e| format!("{what} parameter {text:?} out of range at offset {offset}: {e}"))
}

fn parse_cursor_position(params: &[u8], offset: usize) -> Result<(usize, usize), String> {
    let parts: Vec<&[u8]> = params.split(|b| *b == b';').collect();
    if parts.len() != 2 {
        return Err(format!(
            "cursor move at offset {offset} must be ESC[row;colH, got {:?}",
            String::from_utf8_lossy(params)
        ));
    }
    let row = parse_decimal_u32(parts[0], "cursor row", offset)? as usize;
    let col = parse_decimal_u32(parts[1], "cursor column", offset)? as usize;
    Ok((row, col))
}

fn parse_sgr(
    params: &[u8],
    fg: &mut Option<Rgb>,
    bg: &mut Option<Rgb>,
    offset: usize,
) -> Result<(Option<Rgb>, Option<Rgb>, bool), String> {
    let mut set_fg = None;
    let mut set_bg = None;
    let mut reset = false;

    if params.is_empty() {
        *fg = None;
        *bg = None;
        return Ok((None, None, true));
    }

    let tokens: Vec<&[u8]> = params.split(|b| *b == b';').collect();
    let mut i = 0usize;
    while i < tokens.len() {
        let code = parse_decimal_u32(tokens[i], "SGR", offset)?;
        match code {
            0 => {
                *fg = None;
                *bg = None;
                set_fg = None;
                set_bg = None;
                reset = true;
                i += 1;
            }
            38 | 48 => {
                if i + 4 >= tokens.len() {
                    return Err(format!(
                        "truncated 24-bit SGR colour at offset {offset}: {:?}",
                        String::from_utf8_lossy(params)
                    ));
                }
                if tokens[i + 1] != b"2" {
                    return Err(format!(
                        "unsupported SGR colour form {:?} at offset {offset} (only 38;2/48;2 supported)",
                        &tokens[i..tokens.len().min(i + 2)]
                    ));
                }
                let r = parse_decimal_u32(tokens[i + 2], "SGR red", offset)?;
                let g = parse_decimal_u32(tokens[i + 3], "SGR green", offset)?;
                let b = parse_decimal_u32(tokens[i + 4], "SGR blue", offset)?;
                let color = Rgb::new(
                    u8::try_from(r)
                        .map_err(|_| format!("SGR red {r} out of range at offset {offset}"))?,
                    u8::try_from(g)
                        .map_err(|_| format!("SGR green {g} out of range at offset {offset}"))?,
                    u8::try_from(b)
                        .map_err(|_| format!("SGR blue {b} out of range at offset {offset}"))?,
                );
                if code == 38 {
                    *fg = Some(color);
                    set_fg = Some(color);
                } else {
                    *bg = Some(color);
                    set_bg = Some(color);
                }
                i += 5;
            }
            other => {
                return Err(format!(
                    "unsupported SGR parameter {other} at offset {offset} (params {:?})",
                    String::from_utf8_lossy(params)
                ));
            }
        }
    }
    Ok((set_fg, set_bg, reset))
}
