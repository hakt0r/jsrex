use std::num::NonZeroU64;

use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindingResource, Buffer, BufferBinding,
    Device, Sampler, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
    TextureView, TextureViewDescriptor,
};

use crate::render::pipelines::{Pipelines, COMPOSITE_UNIFORM_BYTES};

#[allow(dead_code)]
pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub bloom_width: u32,
    pub bloom_height: u32,
    pub hdr: Texture,
    pub hdr_view: TextureView,
    pub depth: Texture,
    pub depth_view: TextureView,
    pub bloom_a: Texture,
    pub bloom_a_view: TextureView,
    pub bloom_b: Texture,
    pub bloom_b_view: TextureView,
    pub bright_bg: BindGroup,
    pub blur_a_bg: BindGroup,
    pub blur_b_bg: BindGroup,
    pub composite_bg: BindGroup,
}

pub fn create(
    device: &Device,
    pipelines: &Pipelines,
    fs_ubo: &Buffer,
    composite_ubo: &Buffer,
    sampler: &Sampler,
    slot_size: u32,
    width: u32,
    height: u32,
) -> Targets {
    let width = width.max(1);
    let height = height.max(1);
    let bloom_width = (width / 2).max(1);
    let bloom_height = (height / 2).max(1);
    let hdr = rgba16(device, "rt-gfx hdr", width, height);
    let depth = texture(
        device,
        "rt-gfx depth",
        width,
        height,
        TextureFormat::Depth32Float,
        TextureUsages::RENDER_ATTACHMENT,
    );
    let bloom_a = rgba16(device, "rt-gfx bloom a", bloom_width, bloom_height);
    let bloom_b = rgba16(device, "rt-gfx bloom b", bloom_width, bloom_height);
    let hdr_view = view(&hdr);
    let depth_view = view(&depth);
    let bloom_a_view = view(&bloom_a);
    let bloom_b_view = view(&bloom_b);
    let bright_bg = fs_bind_group(device, pipelines, &hdr_view, sampler, fs_ubo, slot_size);
    let blur_a_bg = fs_bind_group(device, pipelines, &bloom_a_view, sampler, fs_ubo, slot_size);
    let blur_b_bg = fs_bind_group(device, pipelines, &bloom_b_view, sampler, fs_ubo, slot_size);
    let composite_bg = composite_bind_group(
        device,
        pipelines,
        &hdr_view,
        &bloom_a_view,
        sampler,
        composite_ubo,
    );
    Targets {
        width,
        height,
        bloom_width,
        bloom_height,
        hdr,
        hdr_view,
        depth,
        depth_view,
        bloom_a,
        bloom_a_view,
        bloom_b,
        bloom_b_view,
        bright_bg,
        blur_a_bg,
        blur_b_bg,
        composite_bg,
    }
}

fn rgba16(device: &Device, label: &'static str, width: u32, height: u32) -> Texture {
    texture(
        device,
        label,
        width,
        height,
        TextureFormat::Rgba16Float,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
    )
}

fn texture(
    device: &Device,
    label: &'static str,
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn view(texture: &Texture) -> TextureView {
    texture.create_view(&TextureViewDescriptor::default())
}

fn fs_bind_group(
    device: &Device,
    pipelines: &Pipelines,
    source: &TextureView,
    sampler: &Sampler,
    fs_ubo: &Buffer,
    slot_size: u32,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("rt-gfx fullscreen bg"),
        layout: &pipelines.fs_layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(source),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: fs_ubo,
                    offset: 0,
                    size: NonZeroU64::new(u64::from(slot_size)),
                }),
            },
        ],
    })
}

fn composite_bind_group(
    device: &Device,
    pipelines: &Pipelines,
    scene: &TextureView,
    bloom: &TextureView,
    sampler: &Sampler,
    composite_ubo: &Buffer,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("rt-gfx composite bg"),
        layout: &pipelines.composite_layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(scene),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(bloom),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: composite_ubo,
                    offset: 0,
                    size: NonZeroU64::new(COMPOSITE_UNIFORM_BYTES),
                }),
            },
        ],
    })
}
