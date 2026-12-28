use std::collections::HashMap;
use std::num::NonZeroU64;

use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindingResource, BufferBinding, Color,
    CommandEncoder, Device, IndexFormat, LoadOp, Operations, Queue, RenderPassColorAttachment,
    RenderPassDepthStencilAttachment, RenderPassDescriptor, StoreOp,
};

use crate::frame::{Frame, Instance};
use crate::math;
use crate::render::buffer::{put_mat4, put_u32, put_vec4, GrowBuffer};
use crate::render::gpu_mesh::GpuMesh;
use crate::render::pipelines::Pipelines;
use crate::render::targets::Targets;

const INSTANCE_STRIDE: usize = 96;

pub struct MeshGroup {
    pub mesh: u32,
    pub start: u32,
    pub count: u32,
}

pub struct ViewDraw {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub view_proj: [f32; 16],
    pub bit: u32,
}

pub struct PreparedScene {
    pub scene_bg: BindGroup,
    pub groups: Vec<MeshGroup>,
    pub views: Vec<ViewDraw>,
}

pub struct PrepareArgs<'a> {
    pub device: &'a Device,
    pub queue: &'a Queue,
    pub slot_size: u32,
    pub layout: &'a wgpu::BindGroupLayout,
    pub meshes: &'a HashMap<u32, GpuMesh>,
    pub frame: &'a Frame,
    pub width: u32,
    pub height: u32,
    pub instance_buf: &'a mut GrowBuffer,
    pub uniform_buf: &'a mut GrowBuffer,
}

pub fn prepare(args: PrepareArgs<'_>) -> PreparedScene {
    let drawable = drawable_instances(args.meshes, args.frame);
    let groups = build_groups(&drawable);
    let instance_bytes = encode_instances(&drawable);
    let instance_buffer = args
        .instance_buf
        .ensure(args.device, (instance_bytes.len() as u64).max(INSTANCE_STRIDE as u64));
    if !instance_bytes.is_empty() {
        args.queue.write_buffer(instance_buffer, 0, &instance_bytes);
    }
    let views = build_views(args.frame, args.width, args.height);
    let slots = views.len().saturating_mul(groups.len());
    let uniform_bytes = encode_uniforms(
        args.frame,
        &views,
        &groups,
        slots,
        args.slot_size as usize,
    );
    let uniform_buffer = args.uniform_buf.ensure(
        args.device,
        (uniform_bytes.len() as u64).max(u64::from(args.slot_size)),
    );
    if !uniform_bytes.is_empty() {
        args.queue.write_buffer(uniform_buffer, 0, &uniform_bytes);
    }
    let slot_binding = NonZeroU64::new(u64::from(args.slot_size));
    let scene_bg = args.device.create_bind_group(&BindGroupDescriptor {
        label: Some("rt-gfx scene bg"),
        layout: args.layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: uniform_buffer,
                    offset: 0,
                    size: slot_binding,
                }),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: instance_buffer,
                    offset: 0,
                    size: None,
                }),
            },
        ],
    });
    PreparedScene {
        scene_bg,
        groups,
        views,
    }
}

fn drawable_instances<'a>(meshes: &HashMap<u32, GpuMesh>, frame: &'a Frame) -> Vec<&'a Instance> {
    let mut drawable: Vec<&Instance> = frame
        .instances
        .iter()
        .filter(|instance| meshes.contains_key(&instance.mesh))
        .collect();
    drawable.sort_by_key(|instance| instance.mesh);
    drawable
}

fn build_groups(drawable: &[&Instance]) -> Vec<MeshGroup> {
    let mut groups: Vec<MeshGroup> = Vec::new();
    for (index, instance) in drawable.iter().enumerate() {
        match groups.last_mut() {
            Some(group) if group.mesh == instance.mesh => group.count += 1,
            _ => groups.push(MeshGroup {
                mesh: instance.mesh,
                start: index as u32,
                count: 1,
            }),
        }
    }
    groups
}

fn encode_instances(drawable: &[&Instance]) -> Vec<u8> {
    let mut out = vec![0u8; drawable.len() * INSTANCE_STRIDE];
    for (index, instance) in drawable.iter().enumerate() {
        let base = index * INSTANCE_STRIDE;
        put_mat4(&mut out, base, &instance.model);
        put_vec4(&mut out, base + 64, instance.tint);
        put_vec4(
            &mut out,
            base + 80,
            [
                instance.emissive,
                instance.kind,
                instance.view_mask as f32,
                instance.style,
            ],
        );
    }
    out
}

pub fn build_views(frame: &Frame, width: u32, height: u32) -> Vec<ViewDraw> {
    let mut views = Vec::new();
    for (index, view) in frame.views.iter().enumerate() {
        let Some(rect) = view_pixels(view.rect, width, height) else {
            continue;
        };
        let aspect = rect.2 as f32 / rect.3 as f32;
        let view_proj = math::view_proj(
            [view.eye[0], view.eye[1], view.eye[2]],
            [view.target[0], view.target[1], view.target[2]],
            [view.up[0], view.up[1], view.up[2]],
            view.lens[0],
            aspect,
            view.lens[1],
            view.lens[2],
        );
        views.push(ViewDraw {
            x: rect.0,
            y: rect.1,
            w: rect.2,
            h: rect.3,
            view_proj,
            bit: 1u32 << index,
        });
    }
    views
}

fn view_pixels(rect: [f32; 4], width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let max_w = width as f32;
    let max_h = height as f32;
    let clamp_w = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, max_w)
        } else {
            0.0
        }
    };
    let clamp_h = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, max_h)
        } else {
            0.0
        }
    };
    let x0 = clamp_w(rect[0] * max_w).round() as u32;
    let y0 = clamp_h(rect[1] * max_h).round() as u32;
    let x1 = clamp_w((rect[0] + rect[2]) * max_w).round() as u32;
    let y1 = clamp_h((rect[1] + rect[3]) * max_h).round() as u32;
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    if w == 0 || h == 0 {
        return None;
    }
    Some((x0, y0, w, h))
}

fn encode_uniforms(
    frame: &Frame,
    views: &[ViewDraw],
    groups: &[MeshGroup],
    slots: usize,
    slot_size: usize,
) -> Vec<u8> {
    if slots == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; slots * slot_size];
    for (view_index, view) in views.iter().enumerate() {
        for (group_index, group) in groups.iter().enumerate() {
            let slot = view_index * groups.len() + group_index;
            write_slot(&mut out[slot * slot_size..], frame, view, group);
        }
    }
    out
}

fn write_slot(out: &mut [u8], frame: &Frame, view: &ViewDraw, group: &MeshGroup) {
    put_mat4(out, 0, &view.view_proj);
    put_vec4(out, 64, view_eye(frame, view));
    put_vec4(out, 80, sanitize4(frame.sun));
    put_vec4(out, 96, sanitize4(frame.ambient));
    put_vec4(out, 112, sanitize4(frame.fog));
    put_vec4(out, 128, sanitize_clear(frame.clear));
    put_u32(out, 144, view.bit);
    put_u32(out, 148, group.start);
    put_u32(out, 152, 0);
    put_u32(out, 156, 0);
    put_vec4(out, 160, [sanitize(frame.time), 0.0, 0.0, 0.0]);
}

fn view_eye(frame: &Frame, view: &ViewDraw) -> [f32; 4] {
    let index = view.bit.trailing_zeros() as usize;
    match frame.views.get(index) {
        Some(source) => sanitize4(source.eye),
        None => [0.0; 4],
    }
}


fn sanitize4(values: [f32; 4]) -> [f32; 4] {
    [
        sanitize(values[0]),
        sanitize(values[1]),
        sanitize(values[2]),
        sanitize(values[3]),
    ]
}

fn sanitize_clear(values: [f32; 4]) -> [f32; 4] {
    [sanitize(values[0]), sanitize(values[1]), sanitize(values[2]), 0.0]
}

fn sanitize(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

pub fn encode(
    encoder: &mut CommandEncoder,
    targets: &Targets,
    pipelines: &Pipelines,
    prepared: &PreparedScene,
    meshes: &HashMap<u32, GpuMesh>,
    frame: &Frame,
    slot_size: u32,
) {

    let clear = Color {
        r: sanitize(frame.clear[0]) as f64,
        g: sanitize(frame.clear[1]) as f64,
        b: sanitize(frame.clear[2]) as f64,
        a: 0.0,
    };
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("rt-gfx scene"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &targets.hdr_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(clear),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: &targets.depth_view,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(1.0),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&pipelines.scene);
    let groups_len = prepared.groups.len() as u32;
    for (view_index, view) in prepared.views.iter().enumerate() {
        pass.set_viewport(
            view.x as f32,
            view.y as f32,
            view.w as f32,
            view.h as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(view.x, view.y, view.w, view.h);
        for (group_index, group) in prepared.groups.iter().enumerate() {
            let Some(mesh) = meshes.get(&group.mesh) else {
                continue;
            };
            let offset = (view_index as u32 * groups_len + group_index as u32) * slot_size;
            pass.set_bind_group(0, &prepared.scene_bg, &[offset]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            draw_mesh(&mut pass, mesh, group.count);
        }
    }
}

fn draw_mesh(pass: &mut wgpu::RenderPass<'_>, mesh: &GpuMesh, instances: u32) {
    match &mesh.indices {
        Some(indices) => {
            pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..instances);
        }
        None => {
            pass.draw(0..mesh.vertex_count, 0..instances);
        }
    }
}

