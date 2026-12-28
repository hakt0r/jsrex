use crate::error::gfx;

pub const MAGIC: u32 = 0x3146_474E;
pub const VERSION: u32 = 1;
pub const HEADER_BYTES: usize = 112;
pub const VIEW_BYTES: usize = 80;
pub const INSTANCE_BYTES: usize = 104;
pub const OVERLAY_BYTES: usize = 32;
pub const MAX_VIEWS: u32 = 4;
pub const MAX_INSTANCES: u32 = 8192;
pub const MAX_OVERLAYS: u32 = 1024;
pub const MAX_TEXT_BYTES: u32 = 65536;

pub const FLAG_BLOOM: u32 = 1;
pub const FLAG_SCANLINES: u32 = 2;
pub const FLAG_VIGNETTE: u32 = 4;
pub const FLAG_FXAA: u32 = 8;

#[derive(Debug, Clone)]
pub struct Frame {
    pub flags: u32,
    pub clear: [f32; 4],
    pub fog: [f32; 4],
    pub sun: [f32; 4],
    pub ambient: [f32; 4],
    pub time: f32,
    pub views: Vec<View>,
    pub instances: Vec<Instance>,
    pub overlays: Vec<Overlay>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct View {
    pub rect: [f32; 4],
    pub eye: [f32; 4],
    pub target: [f32; 4],
    pub up: [f32; 4],
    pub lens: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct Instance {
    pub mesh: u32,
    pub view_mask: u32,
    pub tint: [f32; 4],
    pub model: [f32; 16],
    pub emissive: f32,
    pub kind: f32,
    pub style: f32,
}

#[derive(Debug, Clone)]
pub struct Overlay {
    pub kind: u32,
    pub color: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text_offset: u32,
    pub text_len: u32,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            flags: 0,
            clear: [0.01, 0.012, 0.03, 0.0],
            fog: [0.02, 0.01, 0.05, 0.006],
            sun: [0.3, 0.8, 0.2, 1.0],
            ambient: [0.25, 0.25, 0.35, 0.4],
            time: 0.0,
            views: vec![View::default()],
            instances: Vec::new(),
            overlays: Vec::new(),
            text: String::new(),
        }
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            rect: [0.0, 0.0, 1.0, 1.0],
            eye: [0.0, 1.0, 3.0, 0.0],
            target: [0.0, 0.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0, 0.0],
            lens: [0.95, 0.1, 500.0, 0.0],
        }
    }
}

pub fn parse_frame(bytes: &[u8]) -> Result<Frame, String> {
    let mut reader = Reader::new(bytes);
    let magic = reader.u32()?;
    if magic != MAGIC {
        return Err(gfx(format!("bad frame magic {magic:#010x}")));
    }
    let version = reader.u32()?;
    if version != VERSION {
        return Err(gfx(format!("unsupported frame version {version}")));
    }
    let view_count = reader.count(1, MAX_VIEWS, "views")?;
    let instance_count = reader.count(0, MAX_INSTANCES, "instances")?;
    let overlay_count = reader.count(0, MAX_OVERLAYS, "overlays")?;
    let flags = reader.u32()?;
    let text_bytes = reader.count(0, MAX_TEXT_BYTES, "text bytes")?;
    let _reserved = reader.u32()?;
    let clear = reader.vec4()?;
    let fog = reader.vec4()?;
    let sun = reader.vec4()?;
    let ambient = reader.vec4()?;
    let time = reader.f32()?;
    let _pad = (reader.f32()?, reader.f32()?, reader.f32()?);
    let views = parse_views(&mut reader, view_count)?;
    let instances = parse_instances(&mut reader, instance_count)?;
    let mut overlays = parse_overlays(&mut reader, overlay_count)?;
    let text_start = reader.pos;
    let text = parse_text(&mut reader, text_bytes)?;
    normalize_text_offsets(&mut overlays, text_start)?;
    validate_overlays(&overlays, &text)?;
    if reader.remaining() != 0 {
        return Err(gfx("frame has trailing bytes"));
    }
    Ok(Frame {
        flags,
        clear,
        fog,
        sun,
        ambient,
        time,
        views,
        instances,
        overlays,
        text,
    })
}

fn parse_views(reader: &mut Reader, count: u32) -> Result<Vec<View>, String> {
    (0..count)
        .map(|_| {
            Ok(View {
                rect: reader.vec4()?,
                eye: reader.vec4()?,
                target: reader.vec4()?,
                up: reader.vec4()?,
                lens: reader.vec4()?,
            })
        })
        .collect()
}

fn parse_instances(reader: &mut Reader, count: u32) -> Result<Vec<Instance>, String> {
    (0..count)
        .map(|_| {
            let mesh = reader.u32()?;
            let view_mask = reader.u32()?;
            let tint = reader.vec4()?;
            let model = reader.mat4()?;
            let params = reader.vec4()?;
            Ok(Instance {
                mesh,
                view_mask,
                tint,
                model,
                emissive: params[0],
                kind: params[1],
                style: params[2],
            })
        })
        .collect()
}

fn parse_overlays(reader: &mut Reader, count: u32) -> Result<Vec<Overlay>, String> {
    (0..count)
        .map(|_| {
            let kind = reader.u32()?;
            let color = reader.u32()?;
            let x = reader.f32()?;
            let y = reader.f32()?;
            let w = reader.f32()?;
            let h = reader.f32()?;
            let text_offset = reader.u32()?;
            let text_len = reader.u32()?;
            Ok((kind, color, x, y, w, h, text_offset, text_len))
        })
        .map(|result: Result<_, String>| {
            result.and_then(|(kind, color, x, y, w, h, text_offset, text_len)| {
                overlay(kind, color, x, y, w, h, text_offset, text_len)
            })
        })
        .collect()
}

fn overlay(
    kind: u32,
    color: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text_offset: u32,
    text_len: u32,
) -> Result<Overlay, String> {
    if kind > 1 {
        return Err(gfx(format!("unknown overlay kind {kind}")));
    }
    Ok(Overlay {
        kind,
        color,
        x,
        y,
        w,
        h,
        text_offset,
        text_len,
    })
}

fn parse_text(reader: &mut Reader, text_bytes: u32) -> Result<String, String> {
    let bytes = reader.take(text_bytes as usize)?;
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| gfx("frame text blob is not valid UTF-8"))
}

fn normalize_text_offsets(overlays: &mut [Overlay], text_start: usize) -> Result<(), String> {
    for item in overlays.iter_mut().filter(|item| item.kind == 1) {
        let start = item.text_offset as usize;
        if start < text_start {
            return Err(gfx("overlay text offset is outside the text blob"));
        }
        item.text_offset = (start - text_start) as u32;
    }
    Ok(())
}

fn validate_overlays(overlays: &[Overlay], text: &str) -> Result<(), String> {
    let len = text.len() as u64;
    for item in overlays.iter().filter(|item| item.kind == 1) {
        let start = u64::from(item.text_offset);
        let end = start.saturating_add(u64::from(item.text_len));
        if end > len {
            return Err(gfx("overlay text range is outside the text blob"));
        }
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| gfx("truncated frame"))?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn vec4(&mut self) -> Result<[f32; 4], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }

    fn mat4(&mut self) -> Result<[f32; 16], String> {
        let mut out = [0.0; 16];
        for slot in &mut out {
            *slot = self.f32()?;
        }
        Ok(out)
    }

    fn count(&mut self, min: u32, max: u32, what: &str) -> Result<u32, String> {
        let value = self.u32()?;
        if value < min || value > max {
            return Err(gfx(format!("{what} out of range: {value}")));
        }
        Ok(value)
    }
}
