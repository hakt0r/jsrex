use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use super::state::{
    block_on, invalid, parse, reply_u32, to_io, with_gpu, BindEntryInput, GpuState,
    LayoutEntryInput,
};

pub(super) fn create_shader_module(device: u32, code: &str) -> io::Result<u32> {
    with_gpu(|gpu| {
        let module = gpu.device(device)?.create_shader_module(code);
        let id = gpu.id();
        gpu.shaders.insert(id, module);
        Ok(id)
    })
}

pub(super) fn create_bind_group_layout(device: u32, entries: &str) -> io::Result<u32> {
    let entries = parse::<Vec<LayoutEntryInput>>(entries)?
        .into_iter()
        .map(LayoutEntryInput::into_wgpu)
        .collect::<io::Result<Vec<_>>>()?;
    with_gpu(|gpu| {
        let layout = gpu.device(device)?.create_bind_group_layout(&entries);
        let id = gpu.id();
        gpu.bind_group_layouts.insert(id, layout);
        Ok(id)
    })
}

pub(super) fn create_pipeline_layout(device: u32, layouts: &str) -> io::Result<u32> {
    let layouts: Vec<u32> = parse(layouts)?;
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let layouts = layouts
            .into_iter()
            .map(|id| gpu.bind_group_layout(id))
            .collect::<io::Result<Vec<_>>>()?;
        let layout = device.create_pipeline_layout(&layouts);
        let id = gpu.id();
        gpu.pipeline_layouts.insert(id, layout);
        Ok(id)
    })
}

pub(super) fn create_compute_pipeline(
    device: u32,
    layout: i32,
    module: u32,
    entry_point: &str,
) -> io::Result<u32> {
    with_gpu(|gpu| {
        let (device, layout, module) = pipeline_inputs(gpu, device, layout, module)?;
        let pipeline = device.create_compute_pipeline(layout.as_ref(), &module, entry_point);
        let id = gpu.id();
        gpu.pipelines.insert(id, pipeline);
        Ok(id)
    })
}

pub(super) fn create_compute_pipeline_async(
    device: u32,
    layout: i32,
    module: u32,
    entry_point: &str,
) -> io::Result<u32> {
    let (device, layout, module) = with_gpu(|gpu| pipeline_inputs(gpu, device, layout, module))?;
    let pipeline =
        block_on(device.create_compute_pipeline_async(layout.as_ref(), &module, entry_point))
            .map_err(to_io)?;
    with_gpu(|gpu| {
        let id = gpu.id();
        gpu.pipelines.insert(id, pipeline);
        Ok(id)
    })
}

pub(super) fn pipeline_get_bind_group_layout(pipeline: u32, index: u32) -> io::Result<u32> {
    with_gpu(|gpu| {
        let layout = gpu.pipeline(pipeline)?.bind_group_layout(index);
        let id = gpu.id();
        gpu.bind_group_layouts.insert(id, layout);
        Ok(id)
    })
}

pub(super) fn create_bind_group(device: u32, layout: u32, entries: &str) -> io::Result<u32> {
    let entries = parse::<Vec<BindEntryInput>>(entries)?;
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let layout = gpu.bind_group_layout(layout)?;
        let entries = gpu.bind_entries(entries)?;
        let group = device.create_bind_group(&layout, &entries).map_err(to_io)?;
        let id = gpu.id();
        gpu.bind_groups.insert(id, group);
        Ok(id)
    })
}

fn pipeline_inputs(
    gpu: &GpuState,
    device: u32,
    layout: i32,
    module: u32,
) -> io::Result<(
    crate::Device,
    Option<crate::PipelineLayout>,
    crate::ShaderModule,
)> {
    let layout = match layout {
        -1 => None,
        id if id >= 0 => Some(gpu.pipeline_layout(id as u32)?),
        _ => return Err(invalid(format!("unknown pipeline layout {layout}"))),
    };
    Ok((gpu.device(device)?, layout, gpu.shader(module)?))
}

pub(super) unsafe extern "C" fn op_create_shader(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, create_shader_module(args.u32(0), args.str(1)));
}

pub(super) unsafe extern "C" fn op_create_bind_group_layout(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, create_bind_group_layout(args.u32(0), args.str(1)));
}

pub(super) unsafe extern "C" fn op_create_pipeline_layout(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, create_pipeline_layout(args.u32(0), args.str(1)));
}

pub(super) unsafe extern "C" fn op_create_pipeline(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        create_compute_pipeline(args.u32(0), args.f64(1) as i32, args.u32(2), args.str(3)),
    );
}

pub(super) unsafe extern "C" fn op_create_pipeline_async(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        create_compute_pipeline_async(args.u32(0), args.f64(1) as i32, args.u32(2), args.str(3)),
    );
}

pub(super) unsafe extern "C" fn op_pipeline_layout(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        pipeline_get_bind_group_layout(args.u32(0), args.u32(1)),
    );
}

pub(super) unsafe extern "C" fn op_create_bind_group(
    args: *const Arg,
    count: usize,
    out: *mut Out,
) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        create_bind_group(args.u32(0), args.u32(1), args.str(2)),
    );
}
