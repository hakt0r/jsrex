//! The `rt:dev` native module.
//!
//! The op bodies are the same `rt-dev` calls `rt-core` used to wrap; the only
//! difference is the boundary: tagged [`Arg`]s in, a JSON result or an error
//! string out. The JS surface and both `op_core_dev_*` names are unchanged, so
//! an installation without this module fails in `core.op` exactly like any
//! unknown op.

use std::io;
use std::path::Path;

use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn local_cert(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    let result = names(args.json(1))
        .and_then(|names| crate::local_certificate(Path::new(args.str(0)), &names, args.bool(2)));
    reply(&mut out, result.map(|issued| local_cert_json(&issued)));
}

unsafe extern "C" fn csr(args: *const Arg, count: usize, out: *mut Out) {
    // SAFETY: the caller supplies `count` valid args and a writable `out`.
    let (args, mut out) = unsafe { (Args::new(args, count), Ret::new(out)) };
    let result =
        names(args.json(1)).and_then(|names| crate::acme_request(Path::new(args.str(0)), &names));
    reply(&mut out, result.map(|request| csr_json(&request)));
}

fn names(json: &str) -> io::Result<Vec<String>> {
    serde_json::from_str(json).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid names: {error}"),
        )
    })
}

fn reply(out: &mut Ret, result: Result<serde_json::Value, io::Error>) {
    match result {
        Ok(value) => json(out, &value),
        Err(error) => out.error(&format!("rt:dev: {error}")),
    }
}

fn json(out: &mut Ret, value: &serde_json::Value) {
    match serde_json::to_string(value) {
        Ok(text) => out.json(&text),
        Err(error) => out.error(&format!("rt:dev: {error}")),
    }
}

fn local_cert_json(issued: &crate::Issued) -> serde_json::Value {
    serde_json::json!({
        "cert": issued.cert,
        "key": issued.key,
        "ca": issued.ca,
        "certPath": issued.cert_path.to_string_lossy(),
        "keyPath": issued.key_path.to_string_lossy(),
        "caPath": issued.ca_path.to_string_lossy(),
        "reissued": issued.reissued,
    })
}

fn csr_json(request: &crate::Request) -> serde_json::Value {
    serde_json::json!({
        "key": request.key,
        "keyPath": request.key_path.to_string_lossy(),
        "csr": request.csr_der,
    })
}

static OPS: [OpDesc; 2] = [
    OpDesc::slow(Bytes::from_slice(b"op_core_dev_local_cert"), local_cert),
    OpDesc::slow(Bytes::from_slice(b"op_core_dev_csr"), csr),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:dev"),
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
        // SAFETY: the test passes live args and a writable `out`.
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

    fn bool_arg(value: bool) -> Arg {
        Arg {
            kind: rt_plugin::KIND_BOOL,
            num: if value { 1.0 } else { 0.0 },
            wide: 0,
            bytes: Bytes::EMPTY,
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jsrex-plugin-dev-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn leaked(text: String) -> &'static [u8] {
        Box::leak(text.into_bytes().into_boxed_slice())
    }

    fn dir_arg(dir: &std::path::Path) -> Arg {
        string_arg(leaked(dir.to_string_lossy().into_owned()))
    }

    #[test]
    fn local_cert_returns_camel_case_paths() {
        let dir = temp_dir("cert");
        let out = call(
            local_cert,
            &[
                dir_arg(&dir),
                string_arg(br#"["localhost","127.0.0.1"]"#),
                bool_arg(false),
            ],
        );
        assert_eq!(out.kind, KIND_JSON);
        // SAFETY: the returned bytes are alive for the duration of the test.
        let value: serde_json::Value = serde_json::from_str(unsafe { out.bytes.as_str() }).unwrap();
        assert_eq!(value["reissued"], true);
        assert!(value["cert"]
            .as_str()
            .unwrap()
            .contains("BEGIN CERTIFICATE"));
        assert!(value["certPath"].as_str().unwrap().ends_with("cert.pem"));
        assert!(value["keyPath"].as_str().unwrap().ends_with("key.pem"));
        assert!(value["caPath"].as_str().unwrap().ends_with("rootCA.pem"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn csr_returns_a_byte_array() {
        let dir = temp_dir("csr");
        let out = call(csr, &[dir_arg(&dir), string_arg(br#"["example.test"]"#)]);
        assert_eq!(out.kind, KIND_JSON);
        // SAFETY: the returned bytes are alive for the duration of the test.
        let value: serde_json::Value = serde_json::from_str(unsafe { out.bytes.as_str() }).unwrap();
        assert!(value["key"].as_str().unwrap().contains("BEGIN PRIVATE KEY"));
        assert!(value["keyPath"].as_str().unwrap().ends_with("acme-key.pem"));
        assert!(!value["csr"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn invalid_names_is_an_error() {
        let out = call(csr, &[string_arg(b"temp"), string_arg(b"not-json")]);
        assert_eq!(out.kind, KIND_ERROR);
        // SAFETY: the returned bytes are alive for the duration of the test.
        assert!(unsafe { out.bytes.as_str() }.contains("invalid names"));
    }
}
