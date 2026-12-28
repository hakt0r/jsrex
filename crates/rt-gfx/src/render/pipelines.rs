use std::num::NonZeroU64;

use wgpu::{
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendComponent,
    BlendFactor, BlendOperation, BlendState, BufferBindingType, ColorTargetState, ColorWrites,
    CompareFunction, DepthBiasState, DepthStencilState, Device, FragmentState, MultisampleState,
    PipelineLayout, PipelineLayoutDescriptor, PrimitiveState, RenderPipeline,
    RenderPipelineDescriptor, SamplerBindingType, ShaderModule, ShaderModuleDescriptor,
    ShaderSource, ShaderStages, StencilState, TextureFormat, TextureSampleType,
    TextureViewDimension, VertexAttribute, VertexBufferLayout, VertexState, VertexStepMode,
};

pub const SCENE_UNIFORM_BYTES: u32 = 176;
pub const BLUR_UNIFORM_BYTES: u32 = 32;
pub const COMPOSITE_UNIFORM_BYTES: u64 = 64;

const SCENE_ATTRS: [VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
const OVERLAY_ATTRS: [VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];

pub struct Pipelines {
    pub scene: RenderPipeline,
    pub bright: RenderPipeline,
    pub blur: RenderPipeline,
    pub composite: RenderPipeline,
    pub overlay: RenderPipeline,
    pub scene_layout: BindGroupLayout,
    pub fs_layout: BindGroupLayout,
    pub composite_layout: BindGroupLayout,
    pub overlay_layout: BindGroupLayout,
}

pub fn create(device: &Device, format: TextureFormat) -> Pipelines {
    let scene_layout = scene_bgl(device);
    let fs_layout = fs_bgl(device);
    let composite_layout = composite_bgl(device);
    let overlay_layout = overlay_bgl(device);
    let scene_module = shader(device, "rt-gfx scene", include_str!("../shader/scene.wgsl"));
    let bloom_module = shader(device, "rt-gfx bloom", include_str!("../shader/bloom.wgsl"));
    let composite_module = shader(
        device,
        "rt-gfx composite",
        include_str!("../shader/composite.wgsl"),
    );
    let overlay_module = shader(
        device,
        "rt-gfx overlay",
        include_str!("../shader/overlay.wgsl"),
    );
    let scene_pipeline_layout = layout(device, "rt-gfx scene layout", &scene_layout);
    let fs_pipeline_layout = layout(device, "rt-gfx fs layout", &fs_layout);
    let composite_pipeline_layout = layout(device, "rt-gfx composite layout", &composite_layout);
    let overlay_pipeline_layout = layout(device, "rt-gfx overlay layout", &overlay_layout);
    let scene = scene_pipeline(
        device,
        &scene_pipeline_layout,
        &scene_module,
        &scene_layout,
    );
    let bright = fullscreen_pipeline(
        device,
        "rt-gfx bright",
        &fs_pipeline_layout,
        &bloom_module,
        "fs_bright",
        TextureFormat::Rgba16Float,
        None,
    );
    let blur = fullscreen_pipeline(
        device,
        "rt-gfx blur",
        &fs_pipeline_layout,
        &bloom_module,
        "fs_blur",
        TextureFormat::Rgba16Float,
        None,
    );
    let composite = fullscreen_pipeline(
        device,
        "rt-gfx composite",
        &composite_pipeline_layout,
        &composite_module,
        "fs_main",
        format,
        None,
    );
    let overlay = overlay_pipeline(device, &overlay_pipeline_layout, &overlay_module, format);
    let _ = overlay_layout;
    Pipelines {
        scene,
        bright,
        blur,
        composite,
        overlay,
        scene_layout,
        fs_layout,
        composite_layout,
        overlay_layout,
    }
}

fn shader(device: &Device, label: &'static str, source: &'static str) -> ShaderModule {
    device.create_shader_module(ShaderModuleDescriptor {
        label: Some(label),
        source: ShaderSource::Wgsl(source.into()),
    })
}

fn layout(device: &Device, label: &'static str, bgl: &BindGroupLayout) -> PipelineLayout {
    device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    })
}

fn scene_bgl(device: &Device) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("rt-gfx scene"),
        entries: &[
            BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(u64::from(SCENE_UNIFORM_BYTES)),
                },
                count: None,
            },
            BindGroupLayoutEntry {
                binding: 1,
                visibility: ShaderStages::VERTEX,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

fn fs_bgl(device: &Device) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("rt-gfx fullscreen"),
        entries: &[
            texture_entry(0),
            sampler_entry(1),
            BindGroupLayoutEntry {
                binding: 2,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(u64::from(BLUR_UNIFORM_BYTES)),
                },
                count: None,
            },
        ],
    })
}

fn composite_bgl(device: &Device) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("rt-gfx composite"),
        entries: &[
            texture_entry(0),
            texture_entry(1),
            sampler_entry(2),
            BindGroupLayoutEntry {
                binding: 3,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(COMPOSITE_UNIFORM_BYTES),
                },
                count: None,
            },
        ],
    })
}

fn overlay_bgl(device: &Device) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("rt-gfx overlay"),
        entries: &[texture_entry(0), sampler_entry(1)],
    })
}

fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Sampler(SamplerBindingType::Filtering),
        count: None,
    }
}

fn scene_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    module: &ShaderModule,
    _bgl: &BindGroupLayout,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("rt-gfx scene"),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(VertexBufferLayout {
                array_stride: 32,
                step_mode: VertexStepMode::Vertex,
                attributes: &SCENE_ATTRS,
            })],
        },
        fragment: Some(FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format: TextureFormat::Rgba16Float,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Less),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        multisample: MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn fullscreen_pipeline(
    device: &Device,
    label: &'static str,
    layout: &PipelineLayout,
    module: &ShaderModule,
    fragment_entry: &'static str,
    format: TextureFormat,
    blend: Option<BlendState>,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(FragmentState {
            module,
            entry_point: Some(fragment_entry),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend,
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn overlay_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    module: &ShaderModule,
    format: TextureFormat,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("rt-gfx overlay"),
        layout: Some(layout),
        vertex: VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(VertexBufferLayout {
                array_stride: 32,
                step_mode: VertexStepMode::Vertex,
                attributes: &OVERLAY_ATTRS,
            })],
        },
        fragment: Some(FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: Some(alpha_blend()),
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn alpha_blend() -> BlendState {
    BlendState {
        color: BlendComponent {
            src_factor: BlendFactor::SrcAlpha,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        },
        alpha: BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        },
    }
}
