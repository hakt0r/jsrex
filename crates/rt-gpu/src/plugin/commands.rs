use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use super::state::{as_u64, invalid, reply_u32, reply_unit, to_io, with_gpu, PassState};

pub(super) fn create_command_encoder(device: u32) -> io::Result<u32> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let encoder = device.create_command_encoder();
        let id = gpu.id();
        gpu.encoders.insert(id, encoder);
        Ok(id)
    })
}

pub(super) fn begin_compute_pass(encoder: u32) -> io::Result<u32> {
    with_gpu(|gpu| {
        let pass = gpu.encoder_mut(encoder)?.begin_compute_pass();
        let id = gpu.id();
        gpu.passes.insert(id, PassState { encoder, pass });
        Ok(id)
    })
}

pub(super) fn pass_set_pipeline(pass: u32, pipeline: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let pipeline = gpu.pipeline(pipeline)?;
        gpu.pass_mut(pass)?.pass.set_pipeline(&pipeline);
        Ok(())
    })
}

pub(super) fn pass_set_bind_group(pass: u32, index: u32, group: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let group = gpu.bind_group(group)?;
        gpu.pass_mut(pass)?.pass.set_bind_group(index, &group);
        Ok(())
    })
}

pub(super) fn pass_dispatch(pass: u32, x: u32, y: u32, z: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        gpu.pass_mut(pass)?.pass.dispatch_workgroups(x, y, z);
        Ok(())
    })
}

pub(super) fn pass_end(pass: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let recorded = gpu
            .passes
            .remove(&pass)
            .ok_or_else(|| invalid(format!("unknown compute pass {pass}")))?;
        gpu.encoder_mut(recorded.encoder)?
            .record_compute(recorded.pass)
            .map_err(to_io)
    })
}

pub(super) fn copy_buffer(
    encoder: u32,
    source: u32,
    source_offset: f64,
    destination: u32,
    destination_offset: f64,
    size: f64,
) -> io::Result<()> {
    with_gpu(|gpu| {
        let source = gpu.buffer(source)?;
        let destination = gpu.buffer(destination)?;
        gpu.encoder_mut(encoder)?
            .copy_buffer_to_buffer(
                &source,
                as_u64(source_offset, "sourceOffset")?,
                &destination,
                as_u64(destination_offset, "destinationOffset")?,
                as_u64(size, "size")?,
            )
            .map_err(to_io)
    })
}

pub(super) fn clear_buffer(encoder: u32, buffer: u32, offset: f64, size: f64) -> io::Result<()> {
    with_gpu(|gpu| {
        let buffer = gpu.buffer(buffer)?;
        let size = if size < 0.0 {
            None
        } else {
            Some(as_u64(size, "size")?)
        };
        gpu.encoder_mut(encoder)?
            .clear_buffer(&buffer, as_u64(offset, "offset")?, size)
            .map_err(to_io)
    })
}

pub(super) fn finish(encoder: u32) -> io::Result<u32> {
    with_gpu(|gpu| {
        let encoder = gpu
            .encoders
            .remove(&encoder)
            .ok_or_else(|| invalid(format!("unknown command encoder {encoder}")))?;
        let buffer = encoder.finish().map_err(to_io)?;
        let id = gpu.id();
        gpu.command_buffers.insert(id, buffer);
        Ok(id)
    })
}

pub(super) fn submit(device: u32, buffers: Vec<u32>) -> io::Result<()> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffers = buffers
            .into_iter()
            .map(|id| {
                gpu.command_buffers
                    .remove(&id)
                    .ok_or_else(|| invalid(format!("unknown command buffer {id}")))
            })
            .collect::<io::Result<Vec<_>>>()?;
        device.submit(buffers);
        Ok(())
    })
}

pub(super) unsafe extern "C" fn op_create(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, create_command_encoder(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_begin_pass(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, begin_compute_pass(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_set_pipeline(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, pass_set_pipeline(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn op_set_bind_group(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        pass_set_bind_group(args.u32(0), args.u32(1), args.u32(2)),
    );
}

pub(super) unsafe extern "C" fn op_dispatch(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        pass_dispatch(args.u32(0), args.u32(1), args.u32(2), args.u32(3)),
    );
}

pub(super) unsafe extern "C" fn op_end(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, pass_end(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_copy(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        copy_buffer(
            args.u32(0),
            args.u32(1),
            args.f64(2),
            args.u32(3),
            args.f64(4),
            args.f64(5),
        ),
    );
}

pub(super) unsafe extern "C" fn op_clear(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        clear_buffer(args.u32(0), args.u32(1), args.f64(2), args.f64(3)),
    );
}

pub(super) unsafe extern "C" fn op_finish(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, finish(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_submit(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    let buffers = super::state::parse::<Vec<u32>>(args.str(1));
    reply_unit(
        &mut out,
        buffers.and_then(|buffers| submit(args.u32(0), buffers)),
    );
}
