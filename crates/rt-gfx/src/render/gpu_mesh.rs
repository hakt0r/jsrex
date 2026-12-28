use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device, Queue};

use crate::mesh::Mesh;
use crate::render::buffer::f32_bytes;

pub struct GpuMesh {
    pub vertices: Buffer,
    pub indices: Option<Buffer>,
    pub vertex_count: u32,
    pub index_count: u32,
}

pub fn upload(device: &Device, queue: &Queue, mesh: &Mesh) -> GpuMesh {
    let vertex_bytes = f32_bytes(&mesh.vertices);
    let vertices = buffer(
        device,
        "rt-gfx mesh vertices",
        vertex_bytes.len() as u64,
        BufferUsages::VERTEX | BufferUsages::COPY_DST,
    );
    queue.write_buffer(&vertices, 0, &vertex_bytes);
    let indices = upload_indices(device, queue, &mesh.indices);
    GpuMesh {
        vertices,
        indices,
        vertex_count: (mesh.vertices.len() / 8) as u32,
        index_count: mesh.indices.len() as u32,
    }
}

fn upload_indices(device: &Device, queue: &Queue, indices: &[u32]) -> Option<Buffer> {
    if indices.is_empty() {
        return None;
    }
    let raw = u32_bytes(indices);
    let buffer = buffer(
        device,
        "rt-gfx mesh indices",
        raw.len() as u64,
        BufferUsages::INDEX | BufferUsages::COPY_DST,
    );
    queue.write_buffer(&buffer, 0, &raw);
    Some(buffer)
}

fn u32_bytes(values: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn buffer(device: &Device, label: &'static str, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size: size.max(4),
        usage,
        mapped_at_creation: false,
    })
}
