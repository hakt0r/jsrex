use std::io;

use rt_plugin::abi::{Bytes, OpDesc, PluginV1, Ret, ABI_VERSION};

mod nodes;
mod ops;
mod state;

use nodes::*;
use ops::*;

const BUILD_ID: &str = env!("JREX_BUILD_ID");

fn number(out: &mut Ret, result: Result<u32, io::Error>) {
    match result {
        Ok(value) => out.u32(value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn float(out: &mut Ret, result: Result<f64, io::Error>) {
    match result {
        Ok(value) => out.f64(value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn text(out: &mut Ret, result: Result<String, io::Error>) {
    match result {
        Ok(value) => out.string(&value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn unit(out: &mut Ret, result: Result<(), io::Error>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error.to_string()),
    }
}

fn boolean(out: &mut Ret, result: Result<bool, io::Error>) {
    match result {
        Ok(value) => out.boolean(value),
        Err(error) => out.error(&error.to_string()),
    }
}

fn binary(out: &mut Ret, result: Result<Vec<u8>, io::Error>) {
    match result {
        Ok(value) => out.bytes(&value),
        Err(error) => out.error(&error.to_string()),
    }
}

static OPS: [OpDesc; 26] = [
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_new"),
        audio_context_new,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_offline_new"),
        audio_offline_new,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_state"),
        audio_context_state,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_time"),
        audio_context_time,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_resume"),
        audio_context_resume,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_suspend"),
        audio_context_suspend,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_context_close"),
        audio_context_close,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_offline_render"),
        audio_offline_render,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_audio_gain_new"), audio_gain_new),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_oscillator_new"),
        audio_oscillator_new,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_buffer_source_new"),
        audio_buffer_source_new,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_destination_new"),
        audio_destination_new,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_audio_node_param"), audio_node_param),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_param_value"),
        audio_param_value,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_param_set_value"),
        audio_param_set_value,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_param_set_value_at_time"),
        audio_param_set_value_at_time,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_param_linear_ramp"),
        audio_param_linear_ramp,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_param_cancel"),
        audio_param_cancel,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_oscillator_type"),
        audio_oscillator_type,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_oscillator_start"),
        audio_oscillator_start,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_oscillator_stop"),
        audio_oscillator_stop,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_buffer_source_set_buffer"),
        audio_buffer_source_set_buffer,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_buffer_source_loop"),
        audio_buffer_source_loop,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_buffer_source_start"),
        audio_buffer_source_start,
    ),
    OpDesc::slow(
        Bytes::from_slice(b"op_audio_buffer_source_stop"),
        audio_buffer_source_stop,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_audio_connect"), audio_connect),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:audio"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::abi::{Arg, KIND_BOOL, KIND_ERROR, KIND_F64, KIND_U32};

    fn call(
        func: unsafe extern "C" fn(*const Arg, usize, *mut rt_plugin::abi::Out),
        args: &[Arg],
    ) -> rt_plugin::abi::Out {
        let mut out = rt_plugin::abi::Out {
            kind: rt_plugin::abi::KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: rt_plugin::abi::Bytes::EMPTY,
        };
        // SAFETY: the test passes live args and a writable `out`.
        unsafe { func(args.as_ptr(), args.len(), &mut out) };
        out
    }

    fn numbers(values: &[f64]) -> Vec<Arg> {
        values
            .iter()
            .map(|value| Arg {
                kind: KIND_F64,
                num: *value,
                wide: 0,
                bytes: rt_plugin::abi::Bytes::EMPTY,
            })
            .collect()
    }

    #[test]
    fn the_table_lists_every_op_once() {
        assert_eq!(jsrex_plugin_v1.op_count, 26);
        // SAFETY: the op table is static and outlives every reader.
        assert_eq!(unsafe { jsrex_plugin_v1.specifier.as_str() }, "rt:audio");
        for index in 0..OPS.len() {
            // SAFETY: the op table is static and outlives every reader.
            let name = unsafe { OPS[index].name.as_str() };
            assert!(name.starts_with("op_audio_"));
            assert_eq!(
                OPS[..index]
                    .iter()
                    // SAFETY: the op table is static and outlives every reader.
                    .filter(|op| unsafe { op.name.as_str() } == name)
                    .count(),
                0
            );
        }
    }

    #[test]
    fn an_offline_context_renders_bytes() {
        let new = call(audio_offline_new, &numbers(&[1.0, 4.0, 8000.0]));
        assert_eq!(new.kind, KIND_U32);
        let rendered = call(audio_offline_render, &numbers(&[new.num]));
        assert_eq!(rendered.kind, rt_plugin::abi::KIND_BYTES);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert_eq!(unsafe { rendered.bytes.as_slice() }.len(), 16);
    }

    #[test]
    fn an_unknown_context_is_an_error() {
        let out = call(audio_context_state, &numbers(&[999.0]));
        assert_eq!(out.kind, KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert!(unsafe { out.bytes.as_str() }.contains("unknown audio context 999"));
    }

    #[test]
    fn connect_reports_a_missing_node() {
        let out = call(audio_connect, &numbers(&[1.0, 2.0]));
        assert_eq!(out.kind, KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert!(unsafe { out.bytes.as_str() }.contains("unknown audio node"));
    }

    #[test]
    fn a_gain_node_exposes_a_param() {
        let context = call(audio_offline_new, &numbers(&[1.0, 8.0, 8000.0]));
        let gain = call(audio_gain_new, &numbers(&[context.num]));
        assert_eq!(gain.kind, KIND_U32);
        let param = call(audio_node_param, &numbers(&[gain.num, 2.0]));
        assert_eq!(param.kind, KIND_U32);
        let connected = call(audio_connect, &numbers(&[gain.num, gain.num]));
        assert_eq!(connected.kind, KIND_BOOL);
    }
}
