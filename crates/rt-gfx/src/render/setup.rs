use wgpu::{
    AddressMode, Adapter, Backends, BindGroup, BindGroupDescriptor, BindGroupEntry,
    BindGroupLayout, BindingResource, Buffer, BufferDescriptor, BufferUsages, CompositeAlphaMode,
    Device, Extent3d, FilterMode, Instance, InstanceDescriptor, Origin3d, PresentMode,
    PowerPreference, Queue, RequestAdapterOptions, Sampler, SamplerDescriptor, Surface,
    SurfaceCapabilities, SurfaceColorSpace, SurfaceConfiguration, TexelCopyBufferLayout,
    TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor, TextureDimension,
    TextureFormat, TextureUsages, TextureView, TextureViewDescriptor,
};

use crate::error::gfx;
use crate::font;
use crate::util::block_on;

const FS_UNIFORM_SLOTS: u64 = 5;
const COMPOSITE_UNIFORM_BYTES: u64 = 64;

pub struct Buffers {
    pub fs_ubo: Buffer,
    pub composite_ubo: Buffer,
}

impl Buffers {
    pub fn create(device: &Device, slot_size: u32) -> Self {
        let fs_ubo = device.create_buffer(&BufferDescriptor {
            label: Some("rt-gfx fs ubo"),
            size: FS_UNIFORM_SLOTS * u64::from(slot_size),
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let composite_ubo = device.create_buffer(&BufferDescriptor {
            label: Some("rt-gfx composite ubo"),
            size: COMPOSITE_UNIFORM_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            fs_ubo,
            composite_ubo,
        }
    }
}

pub struct SurfaceState {
    pub config: SurfaceConfiguration,
    pub srgb: bool,
}

pub fn create_instance() -> Instance {
    let mut descriptor = InstanceDescriptor::new_without_display_handle();
    descriptor.backends = Backends::VULKAN;
    Instance::new(descriptor)
}

pub fn request_adapter(instance: &Instance, surface: &Surface<'_>) -> Result<Adapter, String> {
    let primary = RequestAdapterOptions {
        power_preference: PowerPreference::HighPerformance,
        compatible_surface: Some(surface),
        ..Default::default()
    };
    if let Ok(adapter) = block_on(instance.request_adapter(&primary)) {
        return Ok(adapter);
    }
    let fallback = RequestAdapterOptions {
        power_preference: PowerPreference::HighPerformance,
        force_fallback_adapter: true,
        compatible_surface: Some(surface),
        ..Default::default()
    };
    block_on(instance.request_adapter(&fallback))
        .map_err(|error| gfx(format!("no Vulkan adapter: {error}")))
}

pub fn configure_surface(
    surface: &Surface<'static>,
    adapter: &Adapter,
    device: &Device,
    size: winit::dpi::PhysicalSize<u32>,
    vsync: bool,
) -> Result<SurfaceState, String> {
    let caps = surface.get_capabilities(adapter);
    let format = choose_format(&caps).ok_or_else(|| gfx("surface exposes no formats"))?;
    let config = SurfaceConfiguration {
        usage: TextureUsages::RENDER_ATTACHMENT,
        format,
        color_space: SurfaceColorSpace::Auto,
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode: if vsync {
            PresentMode::Fifo
        } else {
            PresentMode::AutoNoVsync
        },
        desired_maximum_frame_latency: 2,
        alpha_mode: caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(CompositeAlphaMode::Opaque),
        view_formats: Vec::new(),
    };
    surface.configure(device, &config);
    Ok(SurfaceState {
        config,
        srgb: format.has_srgb_suffix(),
    })
}

fn choose_format(caps: &SurfaceCapabilities) -> Option<TextureFormat> {
    caps.formats
        .iter()
        .copied()
        .find(|format| format.has_srgb_suffix())
        .or_else(|| caps.formats.first().copied())
}

pub fn align_up(value: u32, alignment: u32) -> u32 {
    value.div_ceil(alignment) * alignment
}

pub fn sampler(device: &Device, label: &'static str, filter: FilterMode) -> Sampler {
    device.create_sampler(&SamplerDescriptor {
        label: Some(label),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        ..Default::default()
    })
}

pub fn font_texture(device: &Device, queue: &Queue) -> (Texture, TextureView) {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("rt-gfx font"),
        size: Extent3d {
            width: font::ATLAS_W,
            height: font::ATLAS_H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::R8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let data = font::build_atlas();
    queue.write_texture(
        TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: Origin3d { x: 0, y: 0, z: 0 },
            aspect: TextureAspect::All,
        },
        &data,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(font::row_stride() as u32),
            rows_per_image: Some(font::ATLAS_H),
        },
        Extent3d {
            width: font::ATLAS_W,
            height: font::ATLAS_H,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
}

pub fn font_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    view: &TextureView,
    sampler: &Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("rt-gfx font bg"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}
