use crate::texture::TextureView;
use crate::{Buffer, Error};

/// The WebGPU power preference, with `Default` meaning "let the driver pick".
#[derive(Clone, Copy, Debug, Default)]
pub enum PowerPreference {
    #[default]
    Default,
    LowPower,
    HighPerformance,
}

impl PowerPreference {
    pub(crate) fn to_wgpu(self) -> wgpu::PowerPreference {
        match self {
            Self::Default => wgpu::PowerPreference::None,
            Self::LowPower => wgpu::PowerPreference::LowPower,
            Self::HighPerformance => wgpu::PowerPreference::HighPerformance,
        }
    }
}

/// A `GPUFeatureName` the runtime can hand to `requestDevice`.
#[derive(Clone, Copy, Debug)]
pub enum DeviceFeature {
    ShaderF16,
    TimestampQuery,
}

impl DeviceFeature {
    /// Unknown names are ignored, as the WebGPU spec does for features this
    /// implementation has never heard of. `subgroups` is one of them: the
    /// adapter offers it, but the WGSL extension cannot be compiled.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "shader-f16" => Some(Self::ShaderF16),
            "timestamp-query" => Some(Self::TimestampQuery),
            _ => None,
        }
    }

    pub(crate) fn to_wgpu(self) -> wgpu::Features {
        match self {
            Self::ShaderF16 => wgpu::Features::SHADER_F16,
            Self::TimestampQuery => wgpu::Features::TIMESTAMP_QUERY,
        }
    }
}

/// `GPUErrorFilter`: the error kinds an error scope captures.
#[derive(Clone, Copy, Debug)]
pub enum ErrorFilter {
    Validation,
    OutOfMemory,
    Internal,
}

impl ErrorFilter {
    pub(crate) fn to_wgpu(self) -> wgpu::ErrorFilter {
        match self {
            Self::Validation => wgpu::ErrorFilter::Validation,
            Self::OutOfMemory => wgpu::ErrorFilter::OutOfMemory,
            Self::Internal => wgpu::ErrorFilter::Internal,
        }
    }
}

/// `GPUMapMode`: the access a `mapAsync` call requests.
#[derive(Clone, Copy, Debug)]
pub enum MapMode {
    Read,
    Write,
}

impl MapMode {
    pub(crate) fn to_wgpu(self) -> wgpu::MapMode {
        match self {
            Self::Read => wgpu::MapMode::Read,
            Self::Write => wgpu::MapMode::Write,
        }
    }
}

/// The buffer binding type declared in a bind group layout.
#[derive(Clone, Copy, Debug)]
pub enum BufferBindingType {
    Uniform,
    Storage,
    ReadOnlyStorage,
}

impl BufferBindingType {
    fn to_wgpu(self) -> wgpu::BufferBindingType {
        match self {
            Self::Uniform => wgpu::BufferBindingType::Uniform,
            Self::Storage => wgpu::BufferBindingType::Storage { read_only: false },
            Self::ReadOnlyStorage => wgpu::BufferBindingType::Storage { read_only: true },
        }
    }
}

/// One entry of `device.createBindGroupLayout({ entries })`.
#[derive(Clone, Copy, Debug)]
pub struct BindGroupLayoutEntry {
    pub binding: u32,
    pub visibility: u32,
    pub ty: BufferBindingType,
}

impl BindGroupLayoutEntry {
    pub(crate) fn to_wgpu(self) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding: self.binding,
            visibility: wgpu::wgt::ShaderStagesWebGPU::from_bits_truncate(self.visibility).into(),
            ty: wgpu::BindingType::Buffer {
                ty: self.ty.to_wgpu(),
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }
    }
}

/// One entry of `device.createBindGroup({ entries })`: a buffer slice or a
/// texture view bound at `binding`.
#[derive(Clone, Debug)]
pub enum BindingResource {
    Buffer {
        buffer: Buffer,
        offset: u64,
        size: Option<u64>,
    },
    TextureView(TextureView),
}

#[derive(Clone, Debug)]
pub struct BindGroupEntry {
    pub binding: u32,
    pub resource: BindingResource,
}

impl BindGroupEntry {
    pub(crate) fn to_wgpu(&self) -> Result<wgpu::BindGroupEntry<'_>, Error> {
        let resource = match &self.resource {
            BindingResource::Buffer {
                buffer,
                offset,
                size,
            } => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer.inner,
                offset: *offset,
                size: buffer_binding_size(*size)?,
            }),
            BindingResource::TextureView(view) => wgpu::BindingResource::TextureView(&view.inner),
        };
        Ok(wgpu::BindGroupEntry {
            binding: self.binding,
            resource,
        })
    }
}

fn buffer_binding_size(size: Option<u64>) -> Result<Option<wgpu::BufferSize>, Error> {
    match size {
        Some(size) => {
            let size = wgpu::BufferSize::new(size)
                .ok_or_else(|| Error::Invalid("buffer binding size must be non-zero".into()))?;
            Ok(Some(size))
        }
        None => Ok(None),
    }
}

/// The `requiredLimits` subset `requestDevice` understands. Every field is
/// optional; unset fields keep `wgpu`'s WebGPU-default limit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub max_buffer_size: Option<u64>,
    pub max_storage_buffer_binding_size: Option<u64>,
    pub max_uniform_buffer_binding_size: Option<u64>,
    pub max_bind_groups: Option<u32>,
    pub max_storage_buffers_per_shader_stage: Option<u32>,
    pub max_compute_workgroup_storage_size: Option<u32>,
    pub max_compute_invocations_per_workgroup: Option<u32>,
    pub max_compute_workgroup_size_x: Option<u32>,
    pub max_compute_workgroup_size_y: Option<u32>,
    pub max_compute_workgroup_size_z: Option<u32>,
    pub max_compute_workgroups_per_dimension: Option<u32>,
    pub max_bindings_per_bind_group: Option<u32>,
    pub max_bind_groups_plus_vertex_buffers: Option<u32>,
    pub max_dynamic_uniform_buffers_per_pipeline_layout: Option<u32>,
    pub max_dynamic_storage_buffers_per_pipeline_layout: Option<u32>,
    pub max_sampled_textures_per_shader_stage: Option<u32>,
    pub max_samplers_per_shader_stage: Option<u32>,
    pub max_storage_textures_per_shader_stage: Option<u32>,
    pub max_uniform_buffers_per_shader_stage: Option<u32>,
}

impl Limits {
    pub(crate) fn to_wgpu(self) -> wgpu::Limits {
        let mut limits = wgpu::Limits::default();
        apply_u64(&mut limits.max_buffer_size, self.max_buffer_size);
        apply_u64(
            &mut limits.max_storage_buffer_binding_size,
            self.max_storage_buffer_binding_size,
        );
        apply_u64(
            &mut limits.max_uniform_buffer_binding_size,
            self.max_uniform_buffer_binding_size,
        );
        apply_u32(&mut limits.max_bind_groups, self.max_bind_groups);
        apply_u32(
            &mut limits.max_bindings_per_bind_group,
            self.max_bindings_per_bind_group,
        );
        apply_u32(
            &mut limits.max_bind_groups_plus_vertex_buffers,
            self.max_bind_groups_plus_vertex_buffers,
        );
        apply_u32(
            &mut limits.max_dynamic_uniform_buffers_per_pipeline_layout,
            self.max_dynamic_uniform_buffers_per_pipeline_layout,
        );
        apply_u32(
            &mut limits.max_dynamic_storage_buffers_per_pipeline_layout,
            self.max_dynamic_storage_buffers_per_pipeline_layout,
        );
        apply_u32(
            &mut limits.max_sampled_textures_per_shader_stage,
            self.max_sampled_textures_per_shader_stage,
        );
        apply_u32(
            &mut limits.max_samplers_per_shader_stage,
            self.max_samplers_per_shader_stage,
        );
        apply_u32(
            &mut limits.max_storage_textures_per_shader_stage,
            self.max_storage_textures_per_shader_stage,
        );
        apply_u32(
            &mut limits.max_uniform_buffers_per_shader_stage,
            self.max_uniform_buffers_per_shader_stage,
        );
        apply_u32(
            &mut limits.max_storage_buffers_per_shader_stage,
            self.max_storage_buffers_per_shader_stage,
        );
        apply_u32(
            &mut limits.max_compute_workgroup_storage_size,
            self.max_compute_workgroup_storage_size,
        );
        apply_u32(
            &mut limits.max_compute_invocations_per_workgroup,
            self.max_compute_invocations_per_workgroup,
        );
        apply_u32(
            &mut limits.max_compute_workgroup_size_x,
            self.max_compute_workgroup_size_x,
        );
        apply_u32(
            &mut limits.max_compute_workgroup_size_y,
            self.max_compute_workgroup_size_y,
        );
        apply_u32(
            &mut limits.max_compute_workgroups_per_dimension,
            self.max_compute_workgroups_per_dimension,
        );
        apply_u32(
            &mut limits.max_compute_workgroup_size_z,
            self.max_compute_workgroup_size_z,
        );
        limits
    }
}

fn apply_u64(field: &mut u64, value: Option<u64>) {
    if let Some(value) = value {
        *field = value;
    }
}

fn apply_u32(field: &mut u32, value: Option<u32>) {
    if let Some(value) = value {
        *field = value;
    }
}
