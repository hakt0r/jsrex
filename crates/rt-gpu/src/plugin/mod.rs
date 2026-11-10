use rt_plugin::abi::{Bytes, OpDesc, PluginV1, ABI_VERSION};

mod buffers;
mod commands;
mod device;
mod resources;
mod state;
mod textures;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

static OPS: [OpDesc; 37] = [
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_request_adapter"),
        device::op_request_adapter,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_adapter_info"),
        device::op_adapter_info,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_device_limits"),
        device::op_device_limits,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_request_device"),
        device::op_request_device,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_device_destroy"),
        device::op_destroy,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_device_push_error_scope"),
        device::op_push_error_scope,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_device_pop_error_scope"),
        device::op_pop_error_scope,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_queue_on_submitted_work_done"),
        device::op_work_done,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_buffer"),
        buffers::op_create_buffer,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_gpu_buffer_write"), buffers::op_write),
    OpDesc::slow(Bytes::from_slice(b"op_gpu_buffer_map"), buffers::op_map),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_buffer_get_mapped_range"),
        buffers::op_get_mapped_range,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_buffer_write_mapped"),
        buffers::op_write_mapped,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_gpu_buffer_unmap"), buffers::op_unmap),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_buffer_destroy"),
        buffers::op_destroy,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_shader_module"),
        resources::op_create_shader,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_bind_group_layout"),
        resources::op_create_bind_group_layout,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_pipeline_layout"),
        resources::op_create_pipeline_layout,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_compute_pipeline"),
        resources::op_create_pipeline,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_compute_pipeline_async"),
        resources::op_create_pipeline_async,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_pipeline_get_bind_group_layout"),
        resources::op_pipeline_layout,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_bind_group"),
        resources::op_create_bind_group,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_command_encoder"),
        commands::op_create,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_encoder_begin_compute_pass"),
        commands::op_begin_pass,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_pass_set_pipeline"),
        commands::op_set_pipeline,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_pass_set_bind_group"),
        commands::op_set_bind_group,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_pass_dispatch"),
        commands::op_dispatch,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_gpu_pass_end"), commands::op_end),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_encoder_copy_buffer"),
        commands::op_copy,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_encoder_clear_buffer"),
        commands::op_clear,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_encoder_finish"),
        commands::op_finish,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_queue_submit"),
        commands::op_submit,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_create_texture"),
        textures::op_create,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_texture_create_view"),
        textures::op_create_view,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_texture_destroy"),
        textures::op_destroy,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_texture_export_dmabuf"),
        textures::op_export_dmabuf,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_gpu_queue_write_texture"),
        textures::op_write,
    ),
];

#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:gpu"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn op_names() -> Vec<String> {
        // SAFETY: `OPS` is a static array of descriptors.
        let ops = unsafe { std::slice::from_raw_parts(OPS.as_ptr(), OPS.len()) };
        ops.iter()
            // SAFETY: the op table is static and outlives every reader.
            .map(|op| unsafe { op.name.as_str() }.to_string())
            .collect()
    }

    #[test]
    fn exports_the_frozen_op_names() {
        assert_eq!(
            op_names(),
            [
                "op_gpu_request_adapter",
                "op_gpu_adapter_info",
                "op_gpu_device_limits",
                "op_gpu_request_device",
                "op_gpu_device_destroy",
                "op_gpu_device_push_error_scope",
                "op_gpu_device_pop_error_scope",
                "op_gpu_queue_on_submitted_work_done",
                "op_gpu_create_buffer",
                "op_gpu_buffer_write",
                "op_gpu_buffer_map",
                "op_gpu_buffer_get_mapped_range",
                "op_gpu_buffer_write_mapped",
                "op_gpu_buffer_unmap",
                "op_gpu_buffer_destroy",
                "op_gpu_create_shader_module",
                "op_gpu_create_bind_group_layout",
                "op_gpu_create_pipeline_layout",
                "op_gpu_create_compute_pipeline",
                "op_gpu_create_compute_pipeline_async",
                "op_gpu_pipeline_get_bind_group_layout",
                "op_gpu_create_bind_group",
                "op_gpu_create_command_encoder",
                "op_gpu_encoder_begin_compute_pass",
                "op_gpu_pass_set_pipeline",
                "op_gpu_pass_set_bind_group",
                "op_gpu_pass_dispatch",
                "op_gpu_pass_end",
                "op_gpu_encoder_copy_buffer",
                "op_gpu_encoder_clear_buffer",
                "op_gpu_encoder_finish",
                "op_gpu_queue_submit",
                "op_gpu_create_texture",
                "op_gpu_texture_create_view",
                "op_gpu_texture_destroy",
                "op_gpu_texture_export_dmabuf",
                "op_gpu_queue_write_texture",
            ]
        );
    }

    #[test]
    fn specifier_and_count_match_the_table() {
        // SAFETY: the op table is static and outlives every reader.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_str() }, "rt:gpu");
        assert_eq!(jsrex_plugin_v1.abi, ABI_VERSION);
        assert_eq!(jsrex_plugin_v1.op_count, 37);
    }
}
