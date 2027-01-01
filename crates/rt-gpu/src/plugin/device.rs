use std::io;

use rt_plugin::abi::{Arg, Args, Out, Ret};
use serde::Serialize;

use crate::PowerPreference;

use super::state::{
    block_on, invalid, parse, reply_json, reply_u32, reply_unit, to_io, with_gpu, LimitInput,
};

#[derive(Serialize)]
pub(super) struct AdapterReply {
    adapter: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LimitsReply {
    max_buffer_size: f64,
    max_storage_buffer_binding_size: u64,
    max_uniform_buffer_binding_size: u64,
    max_storage_buffers_per_shader_stage: u64,
    max_compute_workgroup_storage_size: u64,
    max_compute_invocations_per_workgroup: u64,
    max_compute_workgroup_size_x: u64,
    max_compute_workgroup_size_y: u64,
    max_compute_workgroup_size_z: u64,
    max_compute_workgroups_per_dimension: u64,
    min_uniform_buffer_offset_alignment: u64,
    min_storage_buffer_offset_alignment: u64,
    max_bind_groups: u64,
    max_bindings_per_bind_group: u64,
    max_bind_groups_plus_vertex_buffers: u64,
    max_dynamic_uniform_buffers_per_pipeline_layout: u64,
    max_dynamic_storage_buffers_per_pipeline_layout: u64,
    max_sampled_textures_per_shader_stage: u64,
    max_samplers_per_shader_stage: u64,
    max_storage_textures_per_shader_stage: u64,
    max_uniform_buffers_per_shader_stage: u64,
}

impl From<crate::SupportedLimits> for LimitsReply {
    fn from(limits: crate::SupportedLimits) -> Self {
        Self {
            max_buffer_size: limits.max_buffer_size as f64,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_uniform_buffer_binding_size: limits.max_uniform_buffer_binding_size,
            max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage,
            max_compute_workgroup_storage_size: limits.max_compute_workgroup_storage_size,
            max_compute_invocations_per_workgroup: limits.max_compute_invocations_per_workgroup,
            max_compute_workgroup_size_x: limits.max_compute_workgroup_size_x,
            max_compute_workgroup_size_y: limits.max_compute_workgroup_size_y,
            max_compute_workgroup_size_z: limits.max_compute_workgroup_size_z,
            max_compute_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            min_uniform_buffer_offset_alignment: limits.min_uniform_buffer_offset_alignment,
            min_storage_buffer_offset_alignment: limits.min_storage_buffer_offset_alignment,
            max_bind_groups: limits.max_bind_groups,
            max_bindings_per_bind_group: limits.max_bindings_per_bind_group,
            max_bind_groups_plus_vertex_buffers: limits.max_bind_groups_plus_vertex_buffers,
            max_dynamic_uniform_buffers_per_pipeline_layout: limits
                .max_dynamic_uniform_buffers_per_pipeline_layout,
            max_dynamic_storage_buffers_per_pipeline_layout: limits
                .max_dynamic_storage_buffers_per_pipeline_layout,
            max_sampled_textures_per_shader_stage: limits.max_sampled_textures_per_shader_stage,
            max_samplers_per_shader_stage: limits.max_samplers_per_shader_stage,
            max_storage_textures_per_shader_stage: limits.max_storage_textures_per_shader_stage,
            max_uniform_buffers_per_shader_stage: limits.max_uniform_buffers_per_shader_stage,
        }
    }
}

#[derive(Serialize)]
pub(super) struct AdapterInfoReply {
    name: String,
    vendor: u32,
    device: u32,
    driver: String,
    backend: String,
    description: String,
    architecture: String,
    dmabuf: bool,
    limits: LimitsReply,
    features: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct ScopeReply {
    error: Option<String>,
}

pub(super) fn request_adapter(power: i32) -> io::Result<AdapterReply> {
    let instance = with_gpu(|gpu| gpu.instance());
    let adapter = block_on(instance.request_adapter(power_preference(power))).map_err(to_io)?;
    let Some(adapter) = adapter else {
        return Ok(AdapterReply { adapter: None });
    };
    with_gpu(|gpu| {
        let id = gpu.id();
        gpu.adapters.insert(id, adapter);
        Ok(AdapterReply { adapter: Some(id) })
    })
}

pub(super) fn adapter_info(adapter: u32) -> io::Result<AdapterInfoReply> {
    with_gpu(|gpu| {
        let adapter = gpu.adapter(adapter)?;
        let info = adapter.info();
        Ok(AdapterInfoReply {
            name: info.name,
            vendor: info.vendor,
            device: info.device,
            driver: info.driver,
            backend: info.backend,
            description: info.description,
            architecture: info.architecture,
            dmabuf: info.dmabuf,
            limits: adapter.limits().into(),
            features: adapter.features(),
        })
    })
}

pub(super) fn device_limits(device: u32) -> io::Result<LimitsReply> {
    with_gpu(|gpu| Ok(gpu.device(device)?.limits().into()))
}

pub(super) fn request_device(adapter: u32, features: &str, limits: &str) -> io::Result<u32> {
    let features: Vec<String> = parse(features)?;
    let limits: LimitInput = parse(limits)?;
    let wanted = features
        .iter()
        .filter_map(|name| crate::DeviceFeature::from_name(name))
        .collect::<Vec<_>>();
    let adapter = with_gpu(|gpu| gpu.adapter(adapter))?;
    let device = block_on(adapter.request_device(&wanted, limits.into())).map_err(to_io)?;
    with_gpu(|gpu| {
        let id = gpu.id();
        gpu.devices.insert(id, device);
        Ok(id)
    })
}

pub(super) fn destroy(id: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let device = gpu
            .devices
            .remove(&id)
            .ok_or_else(|| invalid(format!("unknown device {id}")))?;
        gpu.error_scopes.remove(&id);
        device.destroy();
        Ok(())
    })
}

pub(super) fn push_error_scope(device: u32, filter: u32) -> io::Result<()> {
    with_gpu(|gpu| {
        let handle = gpu.device(device)?;
        let scope = handle.push_error_scope(error_filter(filter)?);
        gpu.error_scopes.entry(device).or_default().push(scope);
        Ok(())
    })
}

pub(super) fn pop_error_scope(device: u32) -> io::Result<ScopeReply> {
    let (handle, scope) = with_gpu(|gpu| {
        let handle = gpu.device(device)?;
        let scope = gpu
            .error_scopes
            .get_mut(&device)
            .and_then(Vec::pop)
            .ok_or_else(|| invalid("popErrorScope without a matching pushErrorScope".into()))?;
        Ok::<_, io::Error>((handle, scope))
    })?;
    Ok(ScopeReply {
        error: block_on(handle.pop_error_scope(scope)),
    })
}

pub(super) fn on_submitted_work_done(device: u32) -> io::Result<()> {
    let handle = with_gpu(|gpu| gpu.device(device))?;
    block_on(handle.wait_for_submitted_work());
    Ok(())
}

fn error_filter(filter: u32) -> io::Result<crate::ErrorFilter> {
    match filter {
        1 => Ok(crate::ErrorFilter::Validation),
        2 => Ok(crate::ErrorFilter::OutOfMemory),
        3 => Ok(crate::ErrorFilter::Internal),
        other => Err(invalid(format!("unknown error filter {other}"))),
    }
}

fn power_preference(power: i32) -> PowerPreference {
    match power {
        1 => PowerPreference::LowPower,
        2 => PowerPreference::HighPerformance,
        _ => PowerPreference::Default,
    }
}

pub(super) unsafe extern "C" fn op_request_adapter(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_json(&mut out, request_adapter(args.f64(0) as i32));
}

pub(super) unsafe extern "C" fn op_adapter_info(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_json(&mut out, adapter_info(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_device_limits(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_json(&mut out, device_limits(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_request_device(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_u32(
        &mut out,
        request_device(args.u32(0), args.str(1), args.str(2)),
    );
}

pub(super) unsafe extern "C" fn op_destroy(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, destroy(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_push_error_scope(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, push_error_scope(args.u32(0), args.u32(1)));
}

pub(super) unsafe extern "C" fn op_pop_error_scope(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_json(&mut out, pop_error_scope(args.u32(0)));
}

pub(super) unsafe extern "C" fn op_work_done(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    reply_unit(&mut out, on_submitted_work_done(args.u32(0)));
}
