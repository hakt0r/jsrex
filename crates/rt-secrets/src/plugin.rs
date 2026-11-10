//! The `rt:secrets` native module.
//!
//! The op bodies are the same `rt-secrets` calls `rt-core` used to wrap; the
//! only difference is the boundary: tagged [`Arg`]s in, a JSON result or an
//! error string out. The JS surface and every `op_secret_*` name are unchanged,
//! so an installation without this module fails in `core.op` exactly like any
//! unknown op.

use std::cell::RefCell;

use serde::Serialize;

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

use crate::{Provider, Secrets};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

thread_local! {
    static STORE: RefCell<Option<Secrets>> = const { RefCell::new(None) };
}

unsafe extern "C" fn secret_info(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(
        &mut out,
        store(args.str(0)).and_then(|store| mapped(store.info())),
    );
}

unsafe extern "C" fn secret_list(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(
        &mut out,
        store(args.str(1)).and_then(|store| mapped(store.list(args.bool(0)))),
    );
}

unsafe extern "C" fn secret_get(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    let result = store(args.str(1))
        .and_then(|store| mapped(store.get(args.str(0))))
        .map(|value| serde_json::json!({ "value": value }));
    reply(&mut out, result);
}

unsafe extern "C" fn secret_set(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    unit(
        &mut out,
        store(args.str(2)).and_then(|store| mapped(store.set(args.str(0), args.str(1)))),
    );
}

unsafe extern "C" fn secret_remove(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    boolean(
        &mut out,
        store(args.str(1)).and_then(|store| mapped(store.remove(args.str(0)))),
    );
}

unsafe extern "C" fn secret_migrate(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    let result = Provider::parse(args.str(0))
        .ok_or_else(|| format!("unknown provider `{}`", args.str(0)))
        .and_then(|target| mapped(base().migrate(target)));
    unit(&mut out, result);
}

fn store(provider: &str) -> Result<Secrets, String> {
    if provider.is_empty() {
        return Ok(base());
    }
    let parsed =
        Provider::parse(provider).ok_or_else(|| format!("unknown provider `{provider}`"))?;
    Ok(base().with_provider(parsed))
}

fn base() -> Secrets {
    STORE.with(|cell| cell.borrow_mut().get_or_insert_with(Secrets::new).clone())
}

fn mapped<T>(result: crate::Result<T>) -> Result<T, String> {
    result.map_err(|error| error.to_string())
}

fn reply<T: Serialize>(out: &mut Ret, result: Result<T, String>) {
    match result {
        Ok(value) => json(out, &value),
        Err(error) => out.error(&error),
    }
}

fn json<T: Serialize>(out: &mut Ret, value: &T) {
    match serde_json::to_string(value) {
        Ok(text) => out.json(&text),
        Err(error) => out.error(&error.to_string()),
    }
}

fn unit(out: &mut Ret, result: Result<(), String>) {
    match result {
        Ok(()) => out.unit(),
        Err(error) => out.error(&error),
    }
}

fn boolean(out: &mut Ret, result: Result<bool, String>) {
    match result {
        Ok(value) => out.boolean(value),
        Err(error) => out.error(&error),
    }
}

static OPS: [OpDesc; 6] = [
    OpDesc::slow(Bytes::from_slice(b"op_secret_info"), secret_info),
    OpDesc::slow(Bytes::from_slice(b"op_secret_list"), secret_list),
    OpDesc::slow(Bytes::from_slice(b"op_secret_get"), secret_get),
    OpDesc::slow(Bytes::from_slice(b"op_secret_set"), secret_set),
    OpDesc::slow(Bytes::from_slice(b"op_secret_remove"), secret_remove),
    OpDesc::slow(Bytes::from_slice(b"op_secret_migrate"), secret_migrate),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:secrets"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::abi::{KIND_ERROR, KIND_JSON, KIND_STR};

    fn call(func: unsafe extern "C" fn(*const Arg, usize, *mut Out), args: &[Arg]) -> Out {
        let mut out = Out {
            kind: rt_plugin::KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
        unsafe { func(args.as_ptr(), args.len(), &mut out) };
        out
    }

    fn string_arg(value: &'static [u8]) -> Arg {
        Arg {
            kind: KIND_STR,
            num: 0.0,
            wide: 0,
            bytes: Bytes::from_slice(value),
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("jsrex-plugin-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok();
        dir
    }

    #[test]
    fn info_returns_json() {
        let dir = temp_dir("info");
        std::env::set_var(rt_paths::STATE_VAR, &dir);
        let out = call(secret_info, &[string_arg(b"plaintext")]);
        assert_eq!(out.kind, KIND_JSON);
        let value: serde_json::Value = serde_json::from_str(unsafe { out.bytes.as_str() }).unwrap();
        assert_eq!(value["provider"], "plaintext");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unknown_provider_is_an_error() {
        let out = call(secret_info, &[string_arg(b"bogus")]);
        assert_eq!(out.kind, KIND_ERROR);
        assert!(unsafe { out.bytes.as_str() }.contains("bogus"));
    }
}
