use crate::error::gfx;

pub const MAX_VERTICES: u32 = 200_000;
pub const MAX_INDICES: u32 = 600_000;
const VERTEX_FLOATS: usize = 8;
const VERTEX_BYTES: usize = VERTEX_FLOATS * 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
}

pub fn parse_mesh(bytes: &[u8]) -> Result<Mesh, String> {
    let (vertex_count, index_count) = read_counts(bytes)?;
    let vertex_bytes = byte_len(vertex_count, VERTEX_BYTES, "vertices")?;
    let index_bytes = byte_len(index_count, 4, "indices")?;
    let expected = 8usize
        .checked_add(vertex_bytes)
        .and_then(|size| size.checked_add(index_bytes))
        .ok_or_else(|| gfx("mesh size overflows"))?;
    check_size(bytes.len(), expected)?;
    let vertices = read_floats(&bytes[8..8 + vertex_bytes]);
    let indices = read_u32s(&bytes[8 + vertex_bytes..]);
    validate_indices(&indices, vertex_count)?;
    Ok(Mesh { vertices, indices })
}

fn read_counts(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.len() < 8 {
        return Err(gfx("truncated mesh header"));
    }
    let vertex_count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let index_count = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if vertex_count == 0 {
        return Err(gfx("mesh has zero vertices"));
    }
    if vertex_count > MAX_VERTICES {
        return Err(gfx(format!("mesh vertices exceed {MAX_VERTICES}")));
    }
    if index_count > MAX_INDICES {
        return Err(gfx(format!("mesh indices exceed {MAX_INDICES}")));
    }
    Ok((vertex_count, index_count))
}

fn byte_len(count: u32, stride: usize, what: &str) -> Result<usize, String> {
    (count as usize)
        .checked_mul(stride)
        .ok_or_else(|| gfx(format!("mesh {what} size overflows")))
}

fn check_size(actual: usize, expected: usize) -> Result<(), String> {
    if actual < expected {
        return Err(gfx("truncated mesh"));
    }
    if actual > expected {
        return Err(gfx("oversized mesh"));
    }
    Ok(())
}

fn read_floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn read_u32s(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn validate_indices(indices: &[u32], vertex_count: u32) -> Result<(), String> {
    match indices.iter().find(|&&index| index >= vertex_count) {
        Some(index) => Err(gfx(format!("mesh index {index} out of range"))),
        None => Ok(()),
    }
}
