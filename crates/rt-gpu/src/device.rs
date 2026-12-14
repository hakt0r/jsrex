use std::future::Future;

use crate::buffer::MapFuture;
use crate::command::{CommandBuffer, CommandEncoder};
use crate::pipeline::{BindGroup, BindGroupLayout, ComputePipeline, PipelineLayout, ShaderModule};
use crate::queue::WorkDoneFuture;
use crate::types::{BindGroupEntry, BindGroupLayoutEntry, ErrorFilter};
use crate::{Buffer, Error, MapMode};

/// One pushed error scope. Popping resolves to the first error the device
/// captured for it, or `None`.
pub struct ErrorScope(Option<wgpu::ErrorScopeGuard>);

/// A logical GPU device and its queue.
#[derive(Clone)]
pub struct Device {
    pub(crate) inner: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
}

impl Device {
    pub(crate) fn new(inner: wgpu::Device, queue: wgpu::Queue) -> Self {
        // wgpu's default handler panics, which aborts the whole runtime on a single validation error. Report it and
        // keep going: a caller reads the failure from the error scope or from the object the call returned.
        inner.on_uncaptured_error(std::sync::Arc::new(|error| eprintln!("jsrex gpu: {error}")));
        Self { inner, queue }
    }

    /// The device's `GPUSupportedLimits`, named as WebGPU names them.
    pub fn limits(&self) -> crate::SupportedLimits {
        let limits = self.inner.limits();
        crate::SupportedLimits {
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

    /// Allocate a buffer from raw WebGPU usage bits.
    pub fn create_buffer(
        &self,
        size: u64,
        usage: u32,
        mapped_at_creation: bool,
    ) -> Result<Buffer, Error> {
        if size == 0 {
            return Err(Error::Invalid("buffer size must be non-zero".into()));
        }
        let usage = wgpu::wgt::BufferUsagesWebGPU::from_bits(usage)
            .map(wgpu::BufferUsages::from)
            .ok_or_else(|| Error::Invalid(format!("unknown buffer usage bits: {usage:#x}")))?;
        let descriptor = wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation,
        };
        Ok(Buffer::new(
            self.inner.create_buffer(&descriptor),
            size,
            usage,
        ))
    }

    /// Compile WGSL. Like `GPUDevice.createShaderModule` this returns at once;
    /// validation failures reach the active error scopes.
    pub fn create_shader_module(&self, code: &str) -> ShaderModule {
        let descriptor = wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(code.into()),
        };
        ShaderModule {
            inner: self.inner.create_shader_module(descriptor),
        }
    }

    pub fn create_bind_group_layout(&self, entries: &[BindGroupLayoutEntry]) -> BindGroupLayout {
        let entries: Vec<_> = entries.iter().map(|entry| entry.to_wgpu()).collect();
        let descriptor = wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        };
        BindGroupLayout {
            inner: self.inner.create_bind_group_layout(&descriptor),
        }
    }

    pub fn create_pipeline_layout(&self, layouts: &[BindGroupLayout]) -> PipelineLayout {
        let layouts: Vec<_> = layouts.iter().map(|layout| Some(&layout.inner)).collect();
        let descriptor = wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &layouts,
            immediate_size: 0,
        };
        PipelineLayout {
            inner: self.inner.create_pipeline_layout(&descriptor),
        }
    }

    pub fn create_compute_pipeline(
        &self,
        layout: Option<&PipelineLayout>,
        module: &ShaderModule,
        entry_point: &str,
    ) -> ComputePipeline {
        let descriptor = wgpu::ComputePipelineDescriptor {
            label: None,
            layout: layout.map(|layout| &layout.inner),
            module: &module.inner,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            cache: None,
        };
        ComputePipeline {
            inner: self.inner.create_compute_pipeline(&descriptor),
        }
    }

    /// The asynchronous pipeline constructor. `wgpu` compiles eagerly, so the
    /// work has already happened once this returns.
    pub async fn create_compute_pipeline_async(
        &self,
        layout: Option<&PipelineLayout>,
        module: &ShaderModule,
        entry_point: &str,
    ) -> Result<ComputePipeline, Error> {
        let scope = self.inner.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = self.create_compute_pipeline(layout, module, entry_point);
        let error = scope.pop().await;
        error.map_or(Ok(pipeline), |error| {
            Err(Error::Validation(error.to_string()))
        })
    }

    pub fn create_bind_group(
        &self,
        layout: &BindGroupLayout,
        entries: &[BindGroupEntry],
    ) -> Result<BindGroup, Error> {
        let entries: Vec<_> = entries
            .iter()
            .map(BindGroupEntry::to_wgpu)
            .collect::<Result<_, _>>()?;
        let descriptor = wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout.inner,
            entries: &entries,
        };
        Ok(BindGroup {
            inner: self.inner.create_bind_group(&descriptor),
        })
    }

    pub fn create_command_encoder(&self) -> CommandEncoder {
        let descriptor = wgpu::CommandEncoderDescriptor { label: None };
        CommandEncoder::new(self.inner.create_command_encoder(&descriptor))
    }

    /// Explicit copy into a `COPY_DST` buffer.
    pub fn write_buffer(&self, buffer: &Buffer, offset: u64, data: &[u8]) {
        self.queue.write_buffer(&buffer.inner, offset, data);
    }

    pub fn submit(&self, buffers: Vec<CommandBuffer>) {
        let _ = self
            .queue
            .submit(buffers.into_iter().map(|buffer| buffer.inner));
    }

    /// Resolve once every submission made before this call has finished.
    pub fn wait_for_submitted_work(&self) -> impl Future<Output = ()> {
        WorkDoneFuture::new(&self.inner, &self.queue)
    }

    /// `GPUDevice.pushErrorScope`.
    pub fn push_error_scope(&self, filter: ErrorFilter) -> ErrorScope {
        ErrorScope(Some(self.inner.push_error_scope(filter.to_wgpu())))
    }

    /// `GPUDevice.popErrorScope`, resolved to the captured message.
    pub async fn pop_error_scope(&self, mut scope: ErrorScope) -> Option<String> {
        let guard = scope.0.take()?;
        guard.pop().await.map(|error| error.to_string())
    }

    /// `mapAsync` for `[offset, offset + size)`. The returned future drives
    /// `Device::poll` until `wgpu` invokes the map callback.
    pub async fn map_buffer(
        &self,
        buffer: &Buffer,
        mode: MapMode,
        offset: u64,
        size: Option<u64>,
    ) -> Result<(), Error> {
        let end = match size {
            Some(size) => offset
                .checked_add(size)
                .ok_or_else(|| Error::Buffer("mapped range overflows".into()))?,
            None => buffer.size(),
        };
        if offset > end || end > buffer.size() {
            return Err(Error::Buffer(format!(
                "range {offset}..{end} is outside a {} byte buffer",
                buffer.size()
            )));
        }
        let future = MapFuture::new(self.inner.clone(), buffer, mode, offset, end);
        future.await
    }

    /// Copy the mapped bytes out. The copy is explicit; JS never receives a
    /// view into driver memory.
    pub fn mapped_range(
        &self,
        buffer: &Buffer,
        offset: u64,
        size: Option<u64>,
    ) -> Result<Vec<u8>, Error> {
        let end = match size {
            Some(size) => offset
                .checked_add(size)
                .ok_or_else(|| Error::Buffer("mapped range overflows".into()))?,
            None => buffer.size(),
        };
        let view = buffer
            .inner
            .get_mapped_range(offset..end)
            .map_err(|error| Error::Buffer(format!("getMappedRange failed: {error}")))?;
        Ok(view.to_vec())
    }

    /// Copy JS bytes back into an already-mapped range. `getMappedRange` hands
    /// out a copy, so writes reach the buffer here, before `unmap`.
    pub fn write_mapped_range(
        &self,
        buffer: &Buffer,
        offset: u64,
        data: &[u8],
    ) -> Result<(), Error> {
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::Buffer("mapped range overflows".into()))?;
        let mut view = buffer
            .inner
            .get_mapped_range_mut(offset..end)
            .map_err(|error| Error::Buffer(format!("getMappedRange failed: {error}")))?;
        view.copy_from_slice(data);
        Ok(())
    }

    pub fn unmap(&self, buffer: &Buffer) {
        buffer.inner.unmap();
    }

    pub fn destroy(&self) {
        self.inner.destroy();
    }
}
