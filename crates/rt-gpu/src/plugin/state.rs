use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use rt_plugin::abi::Ret;

use crate::{
    Adapter, BindGroup, BindGroupEntry, BindGroupLayout, BindingResource, Buffer,
    BufferBindingType, ComputePipeline, Device, Gpu, Limits, PipelineLayout, ShaderModule, Texture,
    TextureView,
};

#[derive(Default)]
pub(super) struct GpuState {
    instance: Option<Arc<Gpu>>,
    next: u32,
    pub(super) adapters: HashMap<u32, Adapter>,
    pub(super) devices: HashMap<u32, Device>,
    pub(super) buffers: HashMap<u32, Buffer>,
    pub(super) textures: HashMap<u32, Texture>,
    pub(super) texture_views: HashMap<u32, TextureView>,
    pub(super) shaders: HashMap<u32, ShaderModule>,
    pub(super) bind_group_layouts: HashMap<u32, BindGroupLayout>,
    pub(super) pipeline_layouts: HashMap<u32, PipelineLayout>,
    pub(super) pipelines: HashMap<u32, ComputePipeline>,
    pub(super) bind_groups: HashMap<u32, BindGroup>,
    pub(super) encoders: HashMap<u32, crate::CommandEncoder>,
    pub(super) passes: HashMap<u32, PassState>,
    pub(super) command_buffers: HashMap<u32, crate::CommandBuffer>,
    pub(super) error_scopes: HashMap<u32, Vec<crate::ErrorScope>>,
}

pub(super) struct PassState {
    pub(super) encoder: u32,
    pub(super) pass: crate::ComputePass,
}

impl GpuState {
    pub(super) fn instance(&mut self) -> Arc<Gpu> {
        Arc::clone(self.instance.get_or_insert_with(|| Arc::new(Gpu::new())))
    }

    pub(super) fn id(&mut self) -> u32 {
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        id
    }

    pub(super) fn adapter(&self, id: u32) -> io::Result<Adapter> {
        get(&self.adapters, id, "adapter")
    }

    pub(super) fn device(&self, id: u32) -> io::Result<Device> {
        get(&self.devices, id, "device")
    }

    pub(super) fn buffer(&self, id: u32) -> io::Result<Buffer> {
        get(&self.buffers, id, "buffer")
    }

    pub(super) fn texture(&self, id: u32) -> io::Result<Texture> {
        get(&self.textures, id, "texture")
    }

    pub(super) fn texture_view(&self, id: u32) -> io::Result<TextureView> {
        get(&self.texture_views, id, "texture view")
    }

    pub(super) fn shader(&self, id: u32) -> io::Result<ShaderModule> {
        get(&self.shaders, id, "shader module")
    }

    pub(super) fn bind_group_layout(&self, id: u32) -> io::Result<BindGroupLayout> {
        get(&self.bind_group_layouts, id, "bind group layout")
    }

    pub(super) fn pipeline_layout(&self, id: u32) -> io::Result<PipelineLayout> {
        get(&self.pipeline_layouts, id, "pipeline layout")
    }

    pub(super) fn pipeline(&self, id: u32) -> io::Result<ComputePipeline> {
        get(&self.pipelines, id, "compute pipeline")
    }

    pub(super) fn bind_group(&self, id: u32) -> io::Result<BindGroup> {
        get(&self.bind_groups, id, "bind group")
    }

    pub(super) fn encoder_mut(&mut self, id: u32) -> io::Result<&mut crate::CommandEncoder> {
        self.encoders
            .get_mut(&id)
            .ok_or_else(|| invalid(format!("unknown command encoder {id}")))
    }

    pub(super) fn pass_mut(&mut self, id: u32) -> io::Result<&mut PassState> {
        self.passes
            .get_mut(&id)
            .ok_or_else(|| invalid(format!("unknown compute pass {id}")))
    }

    pub(super) fn bind_entries(
        &self,
        entries: Vec<BindEntryInput>,
    ) -> io::Result<Vec<BindGroupEntry>> {
        entries
            .into_iter()
            .map(|entry| {
                Ok(BindGroupEntry {
                    binding: entry.binding,
                    resource: self.binding(entry.resource)?,
                })
            })
            .collect()
    }

    fn binding(&self, resource: ResourceInput) -> io::Result<BindingResource> {
        if let Some(id) = resource.texture_view {
            return self.texture_view(id).map(BindingResource::TextureView);
        }
        let buffer = resource
            .buffer
            .ok_or_else(|| invalid("bind group entry has no resource".into()))?;
        Ok(BindingResource::Buffer {
            buffer: self.buffer(buffer)?,
            offset: resource.offset,
            size: resource.size,
        })
    }
}

thread_local! {
    static GPU: RefCell<GpuState> = RefCell::new(GpuState::default());
}

pub(super) fn with_gpu<T>(body: impl FnOnce(&mut GpuState) -> T) -> T {
    GPU.with(|cell| body(&mut cell.borrow_mut()))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct LimitInput {
    max_buffer_size: Option<u64>,
    max_storage_buffer_binding_size: Option<u64>,
    max_uniform_buffer_binding_size: Option<u64>,
    max_bind_groups: Option<u32>,
    max_storage_buffers_per_shader_stage: Option<u32>,
    max_compute_workgroup_storage_size: Option<u32>,
    max_compute_invocations_per_workgroup: Option<u32>,
    max_compute_workgroup_size_x: Option<u32>,
    max_compute_workgroup_size_y: Option<u32>,
    max_compute_workgroup_size_z: Option<u32>,
    max_compute_workgroups_per_dimension: Option<u32>,
    max_bindings_per_bind_group: Option<u32>,
    max_bind_groups_plus_vertex_buffers: Option<u32>,
    max_dynamic_uniform_buffers_per_pipeline_layout: Option<u32>,
    max_dynamic_storage_buffers_per_pipeline_layout: Option<u32>,
    max_sampled_textures_per_shader_stage: Option<u32>,
    max_samplers_per_shader_stage: Option<u32>,
    max_storage_textures_per_shader_stage: Option<u32>,
    max_uniform_buffers_per_shader_stage: Option<u32>,
}

impl From<LimitInput> for Limits {
    fn from(input: LimitInput) -> Self {
        Self {
            max_buffer_size: input.max_buffer_size,
            max_storage_buffer_binding_size: input.max_storage_buffer_binding_size,
            max_uniform_buffer_binding_size: input.max_uniform_buffer_binding_size,
            max_bind_groups: input.max_bind_groups,
            max_storage_buffers_per_shader_stage: input.max_storage_buffers_per_shader_stage,
            max_compute_workgroup_storage_size: input.max_compute_workgroup_storage_size,
            max_compute_invocations_per_workgroup: input.max_compute_invocations_per_workgroup,
            max_compute_workgroup_size_x: input.max_compute_workgroup_size_x,
            max_compute_workgroup_size_y: input.max_compute_workgroup_size_y,
            max_compute_workgroup_size_z: input.max_compute_workgroup_size_z,
            max_compute_workgroups_per_dimension: input.max_compute_workgroups_per_dimension,
            max_bindings_per_bind_group: input.max_bindings_per_bind_group,
            max_bind_groups_plus_vertex_buffers: input.max_bind_groups_plus_vertex_buffers,
            max_dynamic_uniform_buffers_per_pipeline_layout: input
                .max_dynamic_uniform_buffers_per_pipeline_layout,
            max_dynamic_storage_buffers_per_pipeline_layout: input
                .max_dynamic_storage_buffers_per_pipeline_layout,
            max_sampled_textures_per_shader_stage: input.max_sampled_textures_per_shader_stage,
            max_samplers_per_shader_stage: input.max_samplers_per_shader_stage,
            max_storage_textures_per_shader_stage: input.max_storage_textures_per_shader_stage,
            max_uniform_buffers_per_shader_stage: input.max_uniform_buffers_per_shader_stage,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct LayoutEntryInput {
    binding: u32,
    visibility: u32,
    buffer: BindingTypeInput,
}

#[derive(Deserialize)]
struct BindingTypeInput {
    #[serde(rename = "type")]
    kind: String,
}

impl LayoutEntryInput {
    pub(super) fn into_wgpu(self) -> io::Result<crate::BindGroupLayoutEntry> {
        let ty = match self.buffer.kind.as_str() {
            "uniform" => BufferBindingType::Uniform,
            "storage" => BufferBindingType::Storage,
            "read-only-storage" => BufferBindingType::ReadOnlyStorage,
            other => return Err(invalid(format!("unknown buffer binding type '{other}'"))),
        };
        Ok(crate::BindGroupLayoutEntry {
            binding: self.binding,
            visibility: self.visibility,
            ty,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct BindEntryInput {
    binding: u32,
    resource: ResourceInput,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ResourceInput {
    buffer: Option<u32>,
    offset: u64,
    size: Option<u64>,
    texture_view: Option<u32>,
}

fn get<T: Clone>(map: &HashMap<u32, T>, id: u32, what: &str) -> io::Result<T> {
    map.get(&id)
        .cloned()
        .ok_or_else(|| invalid(format!("unknown {what} {id}")))
}

pub(super) fn invalid(message: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("jsrex: gpu: {message}"),
    )
}

pub(super) fn as_u64(value: f64, what: &str) -> io::Result<u64> {
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > u64::MAX as f64 {
        return Err(invalid(format!(
            "{what} must be a non-negative safe integer"
        )));
    }
    Ok(value as u64)
}

pub(super) fn optional_size(value: f64) -> io::Result<Option<u64>> {
    if value < 0.0 {
        return Ok(None);
    }
    as_u64(value, "size").map(Some)
}

pub(super) fn to_io(error: crate::Error) -> io::Error {
    io::Error::other(format!("jsrex: gpu: {error}"))
}

pub(super) fn parse<T: DeserializeOwned>(text: &str) -> io::Result<T> {
    serde_json::from_str(text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))
}

pub(super) fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::park();
    }
}

pub(super) fn reply_unit(out: &mut Ret, result: io::Result<()>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error.to_string()),
    }
}

pub(super) fn reply_u32(out: &mut Ret, result: io::Result<u32>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error.to_string()),
    }
}

pub(super) fn reply_bytes(out: &mut Ret, result: io::Result<Vec<u8>>) {
    match result {
        Ok(bytes) => out.bytes(&bytes),
        Err(error) => out.error(&error.to_string()),
    }
}

pub(super) fn reply_json<T: Serialize>(out: &mut Ret, result: io::Result<T>) {
    let value = match result {
        Ok(value) => value,
        Err(error) => {
            out.error(&error.to_string());
            return;
        }
    };
    match serde_json::to_string(&value) {
        Ok(text) => out.json(&text),
        Err(error) => out.error(&error.to_string()),
    }
}
