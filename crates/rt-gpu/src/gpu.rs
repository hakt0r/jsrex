use crate::device::Device;
use crate::vulkan_image;
use crate::{DeviceFeature, Error, Limits, PowerPreference};

/// A `wgpu` instance restricted to the Linux backends the box can serve.
pub struct Gpu {
    instance: wgpu::Instance,
}

impl Gpu {
    /// Build a Vulkan-only instance. `wgpu` initialises every requested backend
    /// eagerly; the GL backend's EGL/GBM setup opens the DRM card node, and on a
    /// venus guest that wedges the next `vkCreateDevice` behind the X server's
    /// master. The textures this runtime exports are Vulkan dma-bufs anyway, so
    /// GL was never a usable fallback.
    pub fn new() -> Self {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        Self {
            instance: wgpu::Instance::new(descriptor),
        }
    }

    /// Resolve an adapter, or `None` when the machine has no usable GPU.
    pub async fn request_adapter(&self, power: PowerPreference) -> Result<Option<Adapter>, Error> {
        let options = wgpu::RequestAdapterOptions {
            power_preference: power.to_wgpu(),
            ..Default::default()
        };
        match self.instance.request_adapter(&options).await {
            Ok(adapter) => Ok(Some(Adapter { inner: adapter })),
            Err(wgpu::RequestAdapterError::NotFound { .. }) => Ok(None),
            Err(error) => Err(Error::Device(error.to_string())),
        }
    }
}

impl Default for Gpu {
    fn default() -> Self {
        Self::new()
    }
}

/// A physical GPU.
#[derive(Clone)]
pub struct Adapter {
    pub(crate) inner: wgpu::Adapter,
}

impl Adapter {
    /// Ask for a logical device. `features` is the WebGPU `requiredFeatures`
    /// list and `limits` the `requiredLimits` subset; anything the adapter does
    /// not offer is dropped instead of failing the request. Storage-texture
    /// BGRA and dma-buf export are enabled when the adapter offers them,
    /// because the texture surface cannot work without those two.
    pub async fn request_device(
        &self,
        features: &[DeviceFeature],
        limits: Limits,
    ) -> Result<Device, Error> {
        let wanted = features
            .iter()
            .fold(self.transport_features(), |acc, feature| {
                acc | feature.to_wgpu()
            });
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("jsrex-gpu"),
            required_limits: limits.to_wgpu(),
            required_features: wanted & self.inner.features(),
            ..Default::default()
        };
        let (device, queue) = self
            .inner
            .request_device(&descriptor)
            .await
            .map_err(|error| Error::Device(error.to_string()))?;
        Ok(Device::new(device, queue))
    }

    /// A small descriptor of the hardware, for diagnostics.
    pub fn info(&self) -> AdapterInfo {
        let info = self.inner.get_info();
        AdapterInfo {
            name: info.name.clone(),
            vendor: info.vendor,
            device: info.device,
            driver: info.driver,
            backend: format!("{:?}", info.backend),
            // WebGPU names the human-readable field `description`; jsrex kept `name` for its own diagnostics.
            description: info.name,
            architecture: String::new(),
            dmabuf: vulkan_image::export_supported(&self.inner),
        }
    }

    /// The adapter's `GPUSupportedLimits`, named as WebGPU names them.
    pub fn limits(&self) -> SupportedLimits {
        let limits = self.inner.limits();
        SupportedLimits {
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_uniform_buffer_binding_size: limits.max_uniform_buffer_binding_size,
            max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage
                as u64,
            max_compute_workgroup_storage_size: limits.max_compute_workgroup_storage_size as u64,
            max_compute_invocations_per_workgroup: limits.max_compute_invocations_per_workgroup
                as u64,
            max_compute_workgroup_size_x: limits.max_compute_workgroup_size_x as u64,
            max_compute_workgroup_size_y: limits.max_compute_workgroup_size_y as u64,
            max_compute_workgroup_size_z: limits.max_compute_workgroup_size_z as u64,
            max_compute_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension
                as u64,
            min_uniform_buffer_offset_alignment: limits.min_uniform_buffer_offset_alignment as u64,
            min_storage_buffer_offset_alignment: limits.min_storage_buffer_offset_alignment as u64,
            max_bind_groups: limits.max_bind_groups as u64,
            max_bindings_per_bind_group: limits.max_bindings_per_bind_group as u64,
            max_bind_groups_plus_vertex_buffers: limits.max_bind_groups_plus_vertex_buffers as u64,
            max_dynamic_uniform_buffers_per_pipeline_layout: limits
                .max_dynamic_uniform_buffers_per_pipeline_layout
                as u64,
            max_dynamic_storage_buffers_per_pipeline_layout: limits
                .max_dynamic_storage_buffers_per_pipeline_layout
                as u64,
            max_sampled_textures_per_shader_stage: limits.max_sampled_textures_per_shader_stage
                as u64,
            max_samplers_per_shader_stage: limits.max_samplers_per_shader_stage as u64,
            max_storage_textures_per_shader_stage: limits.max_storage_textures_per_shader_stage
                as u64,
            max_uniform_buffers_per_shader_stage: limits.max_uniform_buffers_per_shader_stage
                as u64,
        }
    }

    /// The adapter's optional features, as their WebGPU names.
    pub fn features(&self) -> Vec<String> {
        let features = self.inner.features();
        FEATURE_NAMES
            .iter()
            .filter(|(_, feature)| features.contains(*feature))
            .map(|(name, _)| (*name).to_string())
            .collect()
    }

    fn transport_features(&self) -> wgpu::Features {
        let available = self.inner.features();
        available & wgpu::Features::BGRA8UNORM_STORAGE
    }
}

/// The `GPUAdapterInfo` subset jsrex reports.
#[derive(Clone, Debug)]
pub struct AdapterInfo {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub driver: String,
    pub backend: String,
    pub description: String,
    pub architecture: String,
    pub dmabuf: bool,
}

/// The `GPUSupportedLimits` subset jsrex reports.
#[derive(Clone, Copy, Debug)]
pub struct SupportedLimits {
    pub max_buffer_size: u64,
    pub max_storage_buffer_binding_size: u64,
    pub max_uniform_buffer_binding_size: u64,
    pub max_storage_buffers_per_shader_stage: u64,
    pub max_compute_workgroup_storage_size: u64,
    pub max_compute_invocations_per_workgroup: u64,
    pub max_compute_workgroup_size_x: u64,
    pub max_compute_workgroup_size_y: u64,
    pub max_compute_workgroup_size_z: u64,
    pub max_compute_workgroups_per_dimension: u64,
    pub min_uniform_buffer_offset_alignment: u64,
    pub min_storage_buffer_offset_alignment: u64,
    pub max_bind_groups: u64,
    pub max_bindings_per_bind_group: u64,
    pub max_bind_groups_plus_vertex_buffers: u64,
    pub max_dynamic_uniform_buffers_per_pipeline_layout: u64,
    pub max_dynamic_storage_buffers_per_pipeline_layout: u64,
    pub max_sampled_textures_per_shader_stage: u64,
    pub max_samplers_per_shader_stage: u64,
    pub max_storage_textures_per_shader_stage: u64,
    pub max_uniform_buffers_per_shader_stage: u64,
}

/// Features a WebGPU client may ask for, with the names it knows them by.
///
/// `subgroups` is absent on purpose: `wgpu`'s adapter advertises it, but naga
/// rejects the WGSL `enable subgroups;` extension, so advertising it hands a
/// client shaders we cannot compile.
const FEATURE_NAMES: [(&str, wgpu::Features); 2] = [
    ("shader-f16", wgpu::Features::SHADER_F16),
    ("timestamp-query", wgpu::Features::TIMESTAMP_QUERY),
];
