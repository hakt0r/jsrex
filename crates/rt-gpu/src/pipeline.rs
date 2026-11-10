/// A compiled WGSL module.
#[derive(Clone, Debug)]
pub struct ShaderModule {
    pub(crate) inner: wgpu::ShaderModule,
}

/// A bind group layout (the shape of a bind group's resources).
#[derive(Clone, Debug)]
pub struct BindGroupLayout {
    pub(crate) inner: wgpu::BindGroupLayout,
}

/// A pipeline layout: the ordered bind group layouts a pipeline uses.
#[derive(Clone, Debug)]
pub struct PipelineLayout {
    pub(crate) inner: wgpu::PipelineLayout,
}

/// A compute pipeline.
#[derive(Clone, Debug)]
pub struct ComputePipeline {
    pub(crate) inner: wgpu::ComputePipeline,
}

impl ComputePipeline {
    /// The implicit layout `wgpu` derives when a pipeline is created with
    /// `layout: "auto"`.
    pub fn bind_group_layout(&self, index: u32) -> BindGroupLayout {
        BindGroupLayout {
            inner: self.inner.get_bind_group_layout(index),
        }
    }
}

/// A set of buffer bindings ready for `setBindGroup`.
#[derive(Clone, Debug)]
pub struct BindGroup {
    pub(crate) inner: wgpu::BindGroup,
}
