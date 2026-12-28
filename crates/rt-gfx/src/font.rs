use crate::font_data::GLYPHS;

pub const CELL_W: u32 = 6;
pub const CELL_H: u32 = 8;
pub const GLYPH_W: u32 = 5;
pub const GLYPH_H: u32 = 7;
pub const COLS: u32 = 16;
pub const ROWS: u32 = 7;
pub const ATLAS_W: u32 = COLS * CELL_W;
pub const ATLAS_H: u32 = ROWS * CELL_H;
const MIDDLE_DOT: u32 = 95;
const WHITE_CELL: u32 = 96;
const ROW_STRIDE: usize = 256;

pub fn glyph_count() -> usize {
    GLYPHS.len()
}

pub fn build_atlas() -> Vec<u8> {
    let mut rows = vec![[0u8; ATLAS_W as usize]; ATLAS_H as usize];
    for (index, glyph) in GLYPHS.iter().enumerate() {
        stamp_glyph(&mut rows, index as u32, glyph);
    }
    stamp_white(&mut rows);
    pack_rows(&rows)
}

fn stamp_glyph(rows: &mut [[u8; ATLAS_W as usize]], index: u32, glyph: &[u8; GLYPH_H as usize]) {
    let (col, row) = (index % COLS, index / COLS);
    for (y, bits) in glyph.iter().enumerate() {
        for x in 0..GLYPH_W {
            let on = (bits >> (GLYPH_W - 1 - x)) & 1 != 0;
            if on {
                rows[(row * CELL_H + y as u32) as usize][(col * CELL_W + x) as usize] = 255;
            }
        }
    }
}

fn stamp_white(rows: &mut [[u8; ATLAS_W as usize]]) {
    let col = WHITE_CELL % COLS;
    let row = WHITE_CELL / COLS;
    for y in 0..CELL_H {
        for x in 0..CELL_W {
            rows[(row * CELL_H + y) as usize][(col * CELL_W + x) as usize] = 255;
        }
    }
}

fn pack_rows(rows: &[[u8; ATLAS_W as usize]]) -> Vec<u8> {
    let mut out = vec![0u8; ROW_STRIDE * ATLAS_H as usize];
    for (y, row) in rows.iter().enumerate() {
        out[y * ROW_STRIDE..y * ROW_STRIDE + ATLAS_W as usize].copy_from_slice(row);
    }
    out
}

pub fn cell_uv(index: u32) -> [f32; 4] {
    let col = (index % COLS) as f32;
    let row = (index / COLS) as f32;
    let w = ATLAS_W as f32;
    let h = ATLAS_H as f32;
    [
        col * CELL_W as f32 / w,
        row * CELL_H as f32 / h,
        (col + 1.0) * CELL_W as f32 / w,
        (row + 1.0) * CELL_H as f32 / h,
    ]
}

pub fn white_uv() -> [f32; 2] {
    let col = (WHITE_CELL % COLS) as f32;
    let row = (WHITE_CELL / COLS) as f32;
    let u = (col + 0.5) * CELL_W as f32 / ATLAS_W as f32;
    let v = (row + 0.5) * CELL_H as f32 / ATLAS_H as f32;
    [u, v]
}

pub fn glyph_index(ch: char) -> Option<u32> {
    if ch == '·' || ch == '•' {
        return Some(MIDDLE_DOT);
    }
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        Some(code - 0x20)
    } else {
        None
    }
}

pub fn row_stride() -> usize {
    ROW_STRIDE
}
