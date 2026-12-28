mod buffer;
mod gpu_mesh;
mod overlay;
mod pipelines;
mod post;
mod scene;
mod setup;
mod targets;

use std::collections::HashMap;
use std::sync::Arc;

use winit::window::Window;
use wgpu::{
    BindGroup, Buffer, BufferUsages, CommandEncoderDescriptor, CurrentSurfaceTexture, Device,
    DeviceDescriptor, FilterMode, Queue, Sampler, Surface, SurfaceConfiguration, Texture,
    TextureView, TextureViewDescriptor,
};

use crate::error::gfx;
use crate::frame::{Frame, FLAG_BLOOM};
use crate::options::WindowOptions;
use crate::render::buffer::{f32_bytes, GrowBuffer};
use crate::render::gpu_mesh::GpuMesh;
use crate::render::pipelines::{Pipelines, SCENE_UNIFORM_BYTES};
use crate::render::setup::{
    align_up, configure_surface, create_instance, font_bind_group, font_texture, request_adapter,
    sampler, Buffers,
};
use crate::render::targets::Targets;
use crate::shared::MeshCmd;
use crate::util::block_on;

#[allow(dead_code)]
pub struct Renderer {
    surface: Surface<'static>,
    device: Device,
    queue: Queue,
    config: SurfaceConfiguration,
    srgb: bool,
    pipelines: Pipelines,
    linear_sampler: Sampler,
    nearest_sampler: Sampler,
    font_tex: Texture,
    font_view: TextureView,
    font_bg: BindGroup,
    targets: Targets,
    meshes: HashMap<u32, GpuMesh>,
    instance_buf: GrowBuffer,
    uniform_buf: GrowBuffer,
    overlay_buf: GrowBuffer,
    fs_ubo: Buffer,
    composite_ubo: Buffer,
    slot_size: u32,
    adapter_name: String,
    backend_name: String,
}

impl Renderer {
    pub fn new(window: Arc<Window>, options: &WindowOptions) -> Result<Self, String> {
        let instance = create_instance();
        let surface: Surface<'static> =
            instance
                .create_surface(window.clone())
                .map_err(|error| gfx(format!("create surface: {error}")))?;
        let adapter = request_adapter(&instance, &surface)?;
        let info = adapter.get_info();
        let (device, queue) = block_on(adapter.request_device(&DeviceDescriptor {
            label: Some("rt-gfx"),
            ..Default::default()
        }))
        .map_err(|error| gfx(format!("request device: {error}")))?;
        device.on_uncaptured_error(Arc::new(|error| eprintln!("rt:gfx: gpu error: {error}")));
        let surface_state = configure_surface(&surface, &adapter, &device, window.inner_size(), options.vsync)?;
        let pipelines = pipelines::create(&device, surface_state.config.format);
        let alignment = device.limits().min_uniform_buffer_offset_alignment.max(1) as u32;
        let slot_size = align_up(SCENE_UNIFORM_BYTES, alignment);
        let buffers = Buffers::create(&device, slot_size);
        let linear_sampler = sampler(&device, "rt-gfx linear", FilterMode::Linear);
        let nearest_sampler = sampler(&device, "rt-gfx nearest", FilterMode::Nearest);
        let (font_tex, font_view) = font_texture(&device, &queue);
        let font_bg = font_bind_group(&device, &pipelines.overlay_layout, &font_view, &nearest_sampler);
        let targets = targets::create(
            &device,
            &pipelines,
            &buffers.fs_ubo,
            &buffers.composite_ubo,
            &linear_sampler,
            slot_size,
            surface_state.config.width,
            surface_state.config.height,
        );
        let instance_buf = GrowBuffer::new(
            &device,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
            "rt-gfx instances",
            96,
            96,
        );
        let uniform_buf = GrowBuffer::new(
            &device,
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            "rt-gfx scene uniforms",
            u64::from(slot_size),
            u64::from(slot_size),
        );
        let overlay_buf = GrowBuffer::new(
            &device,
            BufferUsages::VERTEX | BufferUsages::COPY_DST,
            "rt-gfx overlay",
            32 * 6,
            32,
        );
        Ok(Self {
            surface,
            device,
            queue,
            config: surface_state.config,
            srgb: surface_state.srgb,
            pipelines,
            linear_sampler,
            nearest_sampler,
            font_tex,
            font_view,
            font_bg,
            targets,
            meshes: HashMap::new(),
            instance_buf,
            uniform_buf,
            overlay_buf,
            fs_ubo: buffers.fs_ubo,
            composite_ubo: buffers.composite_ubo,
            slot_size,
            adapter_name: info.name,
            backend_name: format!("{:?}", info.backend),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if width == self.config.width && height == self.config.height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.targets = targets::create(
            &self.device,
            &self.pipelines,
            &self.fs_ubo,
            &self.composite_ubo,
            &self.linear_sampler,
            self.slot_size,
            width,
            height,
        );
    }

    pub fn apply_mesh(&mut self, cmd: MeshCmd) {
        match cmd {
            MeshCmd::Create { id, mesh } => {
                let gpu = gpu_mesh::upload(&self.device, &self.queue, &mesh);
                self.meshes.insert(id, gpu);
            }
            MeshCmd::Destroy { id } => {
                self.meshes.remove(&id);
            }
        }
    }

    pub fn info(&self) -> (String, String) {
        (self.adapter_name.clone(), self.backend_name.clone())
    }

    pub fn render(&mut self, frame: &Frame) {
        if self.config.width == 0 || self.config.height == 0 {
            return;
        }
        let surface_texture = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(texture) | CurrentSurfaceTexture::Suboptimal(texture) => texture,
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => return,
        };
        let width = self.config.width;
        let height = self.config.height;
        let overlay_vertices = overlay::build_vertices(frame, width, height, self.srgb);
        let overlay_bytes = f32_bytes(&overlay_vertices);
        let overlay_vertex_count = (overlay_bytes.len() / overlay::VERTEX_BYTES) as u32;
        let overlay_len = overlay_bytes.len() as u64;
        if overlay_len > 0 {
            let buffer = self.overlay_buf.ensure(&self.device, overlay_len);
            self.queue.write_buffer(buffer, 0, &overlay_bytes);
        }
        post::write_fs_uniforms(
            &self.queue,
            &self.fs_ubo,
            self.slot_size,
            self.targets.bloom_width,
            self.targets.bloom_height,
        );
        post::write_composite_uniform(
            &self.queue,
            &self.composite_ubo,
            frame,
            width,
            height,
            self.srgb,
        );
        let prepared = scene::prepare(scene::PrepareArgs {
            device: &self.device,
            queue: &self.queue,
            slot_size: self.slot_size,
            layout: &self.pipelines.scene_layout,
            meshes: &self.meshes,
            frame,
            width,
            height,
            instance_buf: &mut self.instance_buf,
            uniform_buf: &mut self.uniform_buf,
        });
        let surface_view = surface_texture
            .texture
            .create_view(&TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("rt-gfx frame"),
            });
        scene::encode(
            &mut encoder,
            &self.targets,
            &self.pipelines,
            &prepared,
            &self.meshes,
            frame,
            self.slot_size,
        );
        if frame.flags & FLAG_BLOOM != 0 {
            post::encode_bloom(&mut encoder, &self.targets, &self.pipelines, self.slot_size);
        }
        post::encode_composite(&mut encoder, &surface_view, &self.targets, &self.pipelines);
        if overlay_vertex_count > 0 {
            post::encode_overlay(
                &mut encoder,
                &surface_view,
                &self.pipelines,
                &self.font_bg,
                self.overlay_buf.buffer(),
                overlay_len,
            );
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(surface_texture);
    }
}

