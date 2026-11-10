//! The parent-side spawn op.

use std::io;
use std::path::PathBuf;

use deno_core::serde_json::Value;
use deno_core::{op2, OpState};

use crate::body::{ModuleBody, WorkerSpec};

use super::bridge::worker_error;
use super::state::Workers;

/// `op_worker_spawn` — spawn a worker that runs `specifier` on its own thread;
/// returns `[id, stateCell, messagesCell]`.
///
/// The specifier is resolved here (parent side) to an absolute module URL so the
/// worker's fresh runtime can load it: a `rt:` specifier, an absolute path or an
/// absolute URL all work; a bare relative specifier has no referrer and fails
/// loudly. An optional import map path is read on this side too, so a malformed
/// map fails the spawn instead of surfacing later as a worker startup error.
#[op2]
#[serde]
pub(crate) fn op_worker_spawn(
    state: &mut OpState,
    #[string] specifier: String,
    #[string] name: Option<String>,
    #[string] import_map: Option<String>,
) -> Result<(u32, u32, u32), io::Error> {
    let (root, inherited, assets) = {
        let workers = state.borrow::<Workers>();
        (
            workers.root.clone(),
            workers.import_map.clone(),
            workers.assets,
        )
    };
    let empty = rt_core::ImportMap::new();
    let resolve_map = inherited.as_ref().unwrap_or(&empty);
    let resolved =
        rt_core::resolve_specifier(&root, resolve_map, &specifier, "").map_err(worker_error)?;

    let import_map = match import_map {
        Some(path) => {
            let path = PathBuf::from(path);
            let path = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            Some(rt_core::ImportMap::from_file(&path).map_err(worker_error)?)
        }
        None => inherited,
    };

    let state_cell = rt_core::alloc_cell(state, 0u32);
    let messages_cell = rt_core::alloc_cell(state, Value::Array(Vec::new()));

    let body = ModuleBody::new(resolved, root.clone()).with_assets(assets);
    let spec = match import_map {
        Some(map) => WorkerSpec::new(body.with_import_map(map)),
        None => WorkerSpec::new(body),
    };
    let spec = match name {
        Some(name) if !name.is_empty() => spec.named(name),
        _ => spec,
    };
    let workers = state.borrow_mut::<Workers>();
    let id = workers
        .host
        .spawn(spec, state_cell, messages_cell)
        .map_err(worker_error)?;
    Ok((id as u32, state_cell, messages_cell))
}
