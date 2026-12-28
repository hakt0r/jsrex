use wgpu::{Buffer, BufferDescriptor, BufferUsages, Device};

pub struct GrowBuffer {
    buffer: Buffer,
    capacity: u64,
    usage: BufferUsages,
    label: &'static str,
    unit: u64,
}

impl GrowBuffer {
    pub fn new(
        device: &Device,
        usage: BufferUsages,
        label: &'static str,
        min_bytes: u64,
        unit: u64,
    ) -> Self {
        let unit = unit.max(1);
        let capacity = round_capacity(min_bytes.max(unit), unit);
        let buffer = create(device, usage, label, capacity);
        Self {
            buffer,
            capacity,
            usage,
            label,
            unit,
        }
    }

    pub fn ensure(&mut self, device: &Device, bytes: u64) -> &Buffer {
        let needed = round_capacity(bytes.max(self.unit), self.unit);
        if needed > self.capacity {
            self.buffer = create(device, self.usage, self.label, needed);
            self.capacity = needed;
        }
        &self.buffer
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }
}

fn create(device: &Device, usage: BufferUsages, label: &'static str, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

fn round_capacity(bytes: u64, unit: u64) -> u64 {
    let units = bytes.div_ceil(unit).max(1).next_power_of_two();
    units * unit
}

pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

pub fn put_f32(bytes: &mut [u8], offset: usize, value: f32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put_vec4(bytes: &mut [u8], offset: usize, values: [f32; 4]) {
    for (index, value) in values.iter().enumerate() {
        put_f32(bytes, offset + index * 4, *value);
    }
}

pub fn put_mat4(bytes: &mut [u8], offset: usize, values: &[f32; 16]) {
    for (index, value) in values.iter().enumerate() {
        put_f32(bytes, offset + index * 4, *value);
    }
}
