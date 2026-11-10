use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};

use crate::MapMode;

use super::state::{
    as_u64, block_on, invalid, optional_size, reply_bytes, reply_u32, reply_unit, to_io, with_gpu,
};

pub(super) fn create_buffer(
    device: u32,
    size: f64,
    usage: u32,
    mapped_at_creation: bool,
) -> io::Result<u32> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffer = device
            .create_buffer(as_u64(size, "size")?, usage, mapped_at_creation)
            .map_err(to_io)?;
        let id = gpu.id();
        gpu.buffers.insert(id, buffer);
        Ok(id)
    })
}

pub(super) fn write(device: u32, buffer: u32, offset: f64, data: &[u8]) -> io::Result<()> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffer = gpu.buffer(buffer)?;
        device.write_buffer(&buffer, as_u64(offset, "offset")?, data);
        Ok(())
    })
}

pub(super) fn map(device: u32, buffer: u32, mode: u32, offset: f64, size: f64) -> io::Result<()> {
    let (device, buffer) =
        with_gpu(|gpu| Ok::<_, io::Error>((gpu.device(device)?, gpu.buffer(buffer)?)))?;
    let mode = match mode {
        1 => MapMode::Read,
        2 => MapMode::Write,
        other => return Err(invalid(format!("unknown map mode {other}"))),
    };
    block_on(device.map_buffer(
        &buffer,
        mode,
        as_u64(offset, "offset")?,
        optional_size(size)?,
    ))
    .map_err(to_io)
}

pub(super) fn get_mapped_range(
    device: u32,
    buffer: u32,
    offset: f64,
    size: f64,
) -> io::Result<Vec<u8>> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffer = gpu.buffer(buffer)?;
        device
            .mapped_range(&buffer, as_u64(offset, "offset")?, optional_size(size)?)
            .map_err(to_io)
    })
}

pub(super) fn write_mapped(device: u32, buffer: u32, offset: f64, data: &[u8]) -> io::Result<()> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffer = gpu.buffer(buffer)?;
        device
            .write_mapped_range(&buffer, as_u64(offset, "offset")?, data)
            .map_err(to_io)
    })
}

pub(super) fn unmap(device: u32, buffer: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let buffer = gpu.buffer(buffer)?;
        device.unmap(&buffer);
        Ok(())
    })
}

pub(super) fn destroy(buffer: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let buffer = gpu
            .buffers
            .remove(&buffer)
            .ok_or_else(|| invalid(format!("unknown buffer {buffer}")))?;
        buffer.destroy();
        Ok(())
    })
}

pub(super) unsafe extern "C" fn op_create_buffer(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        create_buffer(args.u32(0), args.f64(1), args.u32(2), args.bool(3)),
    );
}

pub(super) unsafe extern "C" fn op_write(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        write(args.u32(0), args.u32(1), args.f64(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_map(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        map(
            args.u32(0),
            args.u32(1),
            args.u32(2),
            args.f64(3),
            args.f64(4),
        ),
    );
}

pub(super) unsafe extern "C" fn op_get_mapped_range(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_bytes(
        &mut out,
        get_mapped_range(args.u32(0), args.u32(1), args.f64(2), args.f64(3)),
    );
}

pub(super) unsafe extern "C" fn op_write_mapped(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        write_mapped(args.u32(0), args.u32(1), args.f64(2), args.bytes(3)),
    );
}

pub(super) unsafe extern "C" fn op_unmap(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, unmap(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn op_destroy(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, destroy(args.u32(0)));
}
