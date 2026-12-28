use wgpu::{
    BindGroup, Buffer, Color, CommandEncoder, LoadOp, Operations, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, StoreOp, TextureView,
};

use crate::frame::Frame;
use crate::render::buffer::{put_u32, put_vec4};
use crate::render::pipelines::{Pipelines, COMPOSITE_UNIFORM_BYTES};
use crate::render::targets::Targets;

const BLOOM_THRESHOLD: f32 = 0.8;
const BLOOM_STRENGTH: f32 = 0.85;
const EXPOSURE: f32 = 1.1;
const FS_SLOTS: usize = 5;
const BLUR_DIRS: [([f32; 2], f32); FS_SLOTS] = [
    ([0.0, 0.0], 0.0),
    ([1.0, 0.0], 1.0),
    ([0.0, 1.0], 1.0),
    ([1.0, 0.0], 2.0),
    ([0.0, 1.0], 2.0),
];

pub fn write_fs_uniforms(
    queue: &Queue,
    fs_ubo: &Buffer,
    slot_size: u32,
    bloom_width: u32,
    bloom_height: u32,
) {
    let stride = slot_size as usize;
    let mut bytes = vec![0u8; FS_SLOTS * stride];
    let bw = bloom_width.max(1) as f32;
    let bh = bloom_height.max(1) as f32;
    for (slot, (dir, scale)) in BLUR_DIRS.iter().enumerate() {
        let base = slot * stride;
        let step = if slot == 0 {
            0.0
        } else if dir[0] != 0.0 {
            scale / bw
        } else {
            scale / bh
        };
        let threshold = if slot == 0 { BLOOM_THRESHOLD } else { 0.0 };
        put_vec4(&mut bytes, base, [dir[0], dir[1], 0.0, 0.0]);
        put_vec4(&mut bytes, base + 16, [step, threshold, 0.0, 0.0]);
    }
    queue.write_buffer(fs_ubo, 0, &bytes);
}

pub fn write_composite_uniform(
    queue: &Queue,
    composite_ubo: &Buffer,
    frame: &Frame,
    width: u32,
    height: u32,
    srgb: bool,
) {
    let mut bytes = vec![0u8; COMPOSITE_UNIFORM_BYTES as usize];
    put_vec4(
        &mut bytes,
        0,
        [
            finite(frame.clear[0]),
            finite(frame.clear[1]),
            finite(frame.clear[2]),
            0.0,
        ],
    );
    put_vec4(
        &mut bytes,
        16,
        [EXPOSURE, finite(frame.time), BLOOM_STRENGTH, 0.0],
    );
    put_vec4(
        &mut bytes,
        32,
        [
            width as f32,
            height as f32,
            if srgb { 1.0 } else { 0.0 },
            0.0,
        ],
    );
    put_u32(&mut bytes, 48, frame.flags);
    put_u32(&mut bytes, 52, 0);
    put_u32(&mut bytes, 56, 0);
    put_u32(&mut bytes, 60, 0);
    queue.write_buffer(composite_ubo, 0, &bytes);
}

fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

pub fn encode_bloom(
    encoder: &mut CommandEncoder,
    targets: &Targets,
    pipelines: &Pipelines,
    slot_size: u32,
) {
    let passes: [(&TextureView, &wgpu::RenderPipeline, &BindGroup, u32); FS_SLOTS] = [
        (&targets.bloom_a_view, &pipelines.bright, &targets.bright_bg, 0),
        (
            &targets.bloom_b_view,
            &pipelines.blur,
            &targets.blur_a_bg,
            1,
        ),
        (
            &targets.bloom_a_view,
            &pipelines.blur,
            &targets.blur_b_bg,
            2,
        ),
        (
            &targets.bloom_b_view,
            &pipelines.blur,
            &targets.blur_a_bg,
            3,
        ),
        (
            &targets.bloom_a_view,
            &pipelines.blur,
            &targets.blur_b_bg,
            4,
        ),
    ];
    for (view, pipeline, bind_group, slot) in passes {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("rt-gfx bloom"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[slot * slot_size]);
        pass.draw(0..3, 0..1);
    }
}

pub fn encode_composite(
    encoder: &mut CommandEncoder,
    target: &TextureView,
    targets: &Targets,
    pipelines: &Pipelines,
) {
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("rt-gfx composite"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color::BLACK),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&pipelines.composite);
    pass.set_bind_group(0, &targets.composite_bg, &[]);
    pass.draw(0..3, 0..1);
}

pub fn encode_overlay(
    encoder: &mut CommandEncoder,
    target: &TextureView,
    pipelines: &Pipelines,
    font_bg: &BindGroup,
    vertex_buffer: &Buffer,
    vertex_bytes: u64,
) {
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("rt-gfx overlay"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Load,
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&pipelines.overlay);
    pass.set_bind_group(0, font_bg, &[]);
    pass.set_vertex_buffer(0, vertex_buffer.slice(..vertex_bytes));
    pass.draw(0..(vertex_bytes / 32) as u32, 0..1);
}
