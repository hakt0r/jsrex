use crate::font;
use crate::frame::{Frame, Overlay};

pub const VERTEX_FLOATS: usize = 8;
pub const VERTEX_BYTES: usize = VERTEX_FLOATS * 4;

pub fn build_vertices(frame: &Frame, width: u32, height: u32, srgb: bool) -> Vec<f32> {
    let mut out = Vec::new();
    for item in &frame.overlays {
        let color = unpack_color(item.color, srgb);
        match item.kind {
            0 => push_rect(&mut out, item, color),
            1 => push_text(&mut out, frame, item, color, width, height),
            _ => {}
        }
    }
    out
}

fn unpack_color(packed: u32, srgb: bool) -> [f32; 4] {
    let r = (packed & 0xff) as f32 / 255.0;
    let g = ((packed >> 8) & 0xff) as f32 / 255.0;
    let b = ((packed >> 16) & 0xff) as f32 / 255.0;
    let a = ((packed >> 24) & 0xff) as f32 / 255.0;
    if srgb {
        [linear(r), linear(g), linear(b), a]
    } else {
        [r, g, b, a]
    }
}

fn linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn push_rect(out: &mut Vec<f32>, item: &Overlay, color: [f32; 4]) {
    let x0 = item.x * 2.0 - 1.0;
    let x1 = (item.x + item.w) * 2.0 - 1.0;
    let y0 = 1.0 - item.y * 2.0;
    let y1 = 1.0 - (item.y + item.h) * 2.0;
    let [u, v] = font::white_uv();
    push_quad(out, [x0, y0], [x1, y1], [u, v, u, v], color);
}

fn push_text(
    out: &mut Vec<f32>,
    frame: &Frame,
    item: &Overlay,
    color: [f32; 4],
    width: u32,
    height: u32,
) {
    let Some(text) = overlay_text(frame, item) else {
        return;
    };
    if width == 0 || height == 0 || !item.w.is_finite() || item.w <= 0.0 {
        return;
    }
    let cell_h = (item.w * height as f32).round().max(1.0);
    let cell_w = (cell_h * 0.75).round().max(1.0);
    let base_x = item.x * width as f32;
    let base_y = item.y * height as f32;
    let top = base_y.round();
    let bottom = (base_y + cell_h).round().max(top + 1.0);
    let missing = font::glyph_index('?').unwrap_or(0);
    for (index, ch) in text.chars().enumerate() {
        if ch == ' ' {
            continue;
        }
        let glyph = font::glyph_index(ch).unwrap_or(missing);
        let left = (base_x + index as f32 * cell_w).round();
        let right = (base_x + (index as f32 + 1.0) * cell_w)
            .round()
            .max(left + 1.0);
        let uv = font::cell_uv(glyph);
        push_quad(
            out,
            [px_x(left, width), px_y(top, height)],
            [px_x(right, width), px_y(bottom, height)],
            uv,
            color,
        );
    }
}

fn overlay_text<'a>(frame: &'a Frame, item: &Overlay) -> Option<&'a str> {
    let start = item.text_offset as usize;
    let end = start.checked_add(item.text_len as usize)?;
    frame.text.get(start..end)
}

fn px_x(px: f32, width: u32) -> f32 {
    (px / width as f32) * 2.0 - 1.0
}

fn px_y(px: f32, height: u32) -> f32 {
    1.0 - (px / height as f32) * 2.0
}

fn push_quad(
    out: &mut Vec<f32>,
    [x0, y0]: [f32; 2],
    [x1, y1]: [f32; 2],
    [u0, v0, u1, v1]: [f32; 4],
    color: [f32; 4],
) {
    vertex(out, [x0, y0], [u0, v0], color);
    vertex(out, [x1, y0], [u1, v0], color);
    vertex(out, [x0, y1], [u0, v1], color);
    vertex(out, [x1, y0], [u1, v0], color);
    vertex(out, [x1, y1], [u1, v1], color);
    vertex(out, [x0, y1], [u0, v1], color);
}

fn vertex(out: &mut Vec<f32>, [x, y]: [f32; 2], [u, v]: [f32; 2], color: [f32; 4]) {
    out.extend_from_slice(&[x, y, u, v, color[0], color[1], color[2], color[3]]);
}
