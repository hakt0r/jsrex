use std::io;
use std::os::fd::IntoRawFd;

use rt_plugin::abi::{Arg, Args, Out, Ret};
use serde::Serialize;

use crate::{Dmabuf, TextureDescriptor, TextureFormat, TextureUpload};

use super::state::{reply_json, reply_u32, reply_unit, to_io, with_gpu};

#[derive(Serialize)]
pub(super) struct DmabufReply {
    fd: i32,
    width: u32,
    height: u32,
    stride: u64,
    format: u32,
}

pub(super) fn create_texture(
    device: u32,
    width: u32,
    height: u32,
    format: &str,
    usage: u32,
) -> io::Result<u32> {
    let descriptor = TextureDescriptor {
        width,
        height,
        format: TextureFormat::from_name(format).map_err(to_io)?,
        usage,
    };
    with_gpu(|gpu| {
        let texture = gpu
            .device(device)?
            .create_texture(&descriptor)
            .map_err(to_io)?;
        let id = gpu.id();
        gpu.textures.insert(id, texture);
        Ok(id)
    })
}

pub(super) fn create_view(texture: u32) -> io::Result<u32> {
    with_gpu(|gpu| {
        let view = gpu.texture(texture)?.create_view();
        let id = gpu.id();
        gpu.texture_views.insert(id, view);
        Ok(id)
    })
}

pub(super) fn destroy(texture: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let texture = gpu
            .textures
            .remove(&texture)
            .ok_or_else(|| super::state::invalid(format!("unknown texture {texture}")))?;
        texture.destroy();
        Ok(())
    })
}

pub(super) fn write_texture(
    device: u32,
    texture: u32,
    data: &[u8],
    bytes_per_row: u32,
    rows_per_image: u32,
    width: u32,
    height: u32,
) -> io::Result<()> {
    let upload = TextureUpload {
        bytes_per_row,
        rows_per_image,
        width,
        height,
    };
    with_gpu(|gpu| {
        let device = gpu.device(device)?;
        let texture = gpu.texture(texture)?;
        device.write_texture(&texture, data, upload).map_err(to_io)
    })
}

pub(super) fn export_dmabuf(texture: u32) -> io::Result<DmabufReply> {
    with_gpu(|gpu| {
        let dmabuf = gpu.texture(texture)?.export_dmabuf().map_err(to_io)?;
        let Dmabuf {
            fd,
            width,
            height,
            stride,
            format,
        } = dmabuf;
        Ok(DmabufReply {
            fd: fd.into_raw_fd(),
            width,
            height,
            stride,
            format,
        })
    })
}

pub(super) unsafe extern "C" fn op_create(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        create_texture(
            args.u32(0),
            args.u32(1),
            args.u32(2),
            args.str(3),
            args.u32(4),
        ),
    );
}

pub(super) unsafe extern "C" fn op_create_view(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(&mut out, create_view(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_destroy(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, destroy(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_export_dmabuf(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_json(&mut out, export_dmabuf(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_write(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(
        &mut out,
        write_texture(
            args.u32(0),
            args.u32(1),
            args.bytes(2),
            args.u32(3),
            args.u32(4),
            args.u32(5),
            args.u32(6),
        ),
    );
}
