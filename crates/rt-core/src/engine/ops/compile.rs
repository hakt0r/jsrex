//! `op_core_compile_bundle` — write a standalone executable from JS-supplied files.

use std::io;
use std::path::Path;

use deno_core::{op2, JsBuffer, OpState};

use super::super::RuntimeState;
use crate::Bundle;

/// Build a compiled program from a flat byte buffer plus per-file lengths.
///
/// The caller passes paths and lengths in order; `data` is the concatenation of
/// every file. The running executable is copied and the payload appended, so
/// `rt:compile` reuses exactly the same mechanism as `jsrex compile`.
#[op2]
#[string]
pub(crate) fn op_core_compile_bundle(
    #[serde] paths: Vec<String>,
    #[serde] lens: Vec<u32>,
    #[string] entry: String,
    #[string] out: String,
    #[string] import_map: String,
    #[buffer] data: JsBuffer,
) -> Result<String, io::Error> {
    let mut bundle = Bundle::new(entry)?;
    let mut offset = 0usize;
    for (path, len) in paths.iter().zip(lens.iter()) {
        let end = offset
            .checked_add(*len as usize)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bundle offset overflow"))?;
        let bytes = data.get(offset..end).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "bundle data is truncated")
        })?;
        bundle.add_blob(path, bytes.to_vec())?;
        offset = end;
    }
    if !import_map.is_empty() {
        bundle.add_import_map(import_map);
    }
    let output = if out.is_empty() {
        Bundle::default_output(bundle.entry())
    } else {
        out
    };
    let exe = std::env::current_exe()?;
    bundle.append_to(&exe, Path::new(&output))?;
    Ok(output)
}

/// `op_core_asset_read` — read one embedded/virtual file, or `null` if absent.
#[op2]
pub(crate) fn op_core_asset_read(
    state: &mut OpState,
    #[string] path: String,
) -> Result<Option<Vec<u8>>, io::Error> {
    let key = path
        .strip_prefix(crate::EMBEDDED_ROOT)
        .map(|rest| rest.trim_start_matches('/'))
        .unwrap_or(path.as_str());
    Ok(state
        .borrow::<RuntimeState>()
        .assets
        .bytes(key)
        .map(<[u8]>::to_vec))
}
