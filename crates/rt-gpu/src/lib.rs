//! Compute-only WebGPU for jsrex, backed by `wgpu`.
//!
//! This crate is engine-free: it exposes an async Rust API and knows nothing
//! about `deno_core`. `rt-core` wraps it in the `op_gpu_*` ops and the
//! `js/rt/web/gpu.js` boot fragment exposes the WebGPU shape to scripts.
//!
//! # Scope
//!
//! Adapters, devices, buffers, textures, shader modules, compute pipelines,
//! bind groups, command encoders and compute passes. No surfaces, windows or
//! swapchains — a headless box is the target. On Vulkan, textures are linear,
//! externally-exportable images so they can leave the process as a dma-buf.
//!
//! # Async
//!
//! Adapter and device requests use `wgpu`'s own futures. Buffer mapping wraps
//! `BufferSlice::map_async` in a future that drives `Device::poll`; there is no
//! global event loop hidden in this crate.
//!
//! # Copies
//!
//! Cross-boundary values are bytes. `read_mapped` and `write` copy into and out
//! of mapped memory explicitly; the copies are named at their call sites.
//! `Device::write_texture` stages bytes into a texture the same way.
//! `Texture::export_dmabuf` copies nothing: it exports the GPU image itself.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod plugin;

mod buffer;
mod command;
mod device;
mod dmabuf;
mod error;
mod gpu;
mod pipeline;
mod queue;
mod texture;
mod types;
mod vulkan_image;

pub use buffer::Buffer;
pub use command::{CommandBuffer, CommandEncoder, ComputePass};
pub use device::{Device, ErrorScope};
pub use dmabuf::Dmabuf;
pub use error::Error;
pub use gpu::{Adapter, AdapterInfo, Gpu, SupportedLimits};
pub use pipeline::{BindGroup, BindGroupLayout, ComputePipeline, PipelineLayout, ShaderModule};
pub use texture::{Texture, TextureDescriptor, TextureFormat, TextureUpload, TextureView};
pub use types::{
    BindGroupEntry, BindGroupLayoutEntry, BindingResource, BufferBindingType, DeviceFeature,
    ErrorFilter, Limits, MapMode, PowerPreference,
};

/// `GPUShaderStage` bits, as WebGPU defines them.
pub mod shader_stage {
    pub const VERTEX: u32 = 1;
    pub const FRAGMENT: u32 = 2;
    pub const COMPUTE: u32 = 4;
}
