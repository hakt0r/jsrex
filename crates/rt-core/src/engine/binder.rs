//! The compile binder: a compiled program binds its own `fetch`.
//!
//! `jsrex deploy` hands a program's `fetch` to a gateway, so a deploy entry
//! never listens. `jsrex compile` produces the whole program instead, and only
//! there the marker file arms this: once the entry's top level has settled and
//! would otherwise go idle, the entry namespace is bound on the address the
//! program's own configuration names. The rules — skip a program that already
//! serves, read the config the way the app does, report why a bind failed —
//! live in `binder.js`; this module only hands it the namespace.

use std::path::Path;

use deno_core::{v8, JsRuntime, ModuleSpecifier, PollEventLoopOptions};

use crate::Error;

use super::js_string;

/// The marker `jsrex compile` records in a bundle; it *is* the binder module.
pub const BINDER: &str = "rt:serve";

/// Bind `entry` on the address its configuration names. Every failure is an
/// [`Error::Bind`], so the caller reports it and exits non-zero.
pub(crate) async fn bind(
    js: &mut JsRuntime,
    entry: &str,
    root: &Path,
    import_map: &crate::ImportMap,
) -> Result<(), Error> {
    let outcome = run(js, entry, root, import_map).await?;
    match field(&outcome, "ok").as_deref() {
        Some("true") => Ok(()),
        _ => Err(Error::Bind(
            field(&outcome, "reason").unwrap_or_else(|| "the binder returned no result".into()),
        )),
    }
}

async fn run(
    js: &mut JsRuntime,
    entry: &str,
    root: &Path,
    import_map: &crate::ImportMap,
) -> Result<String, Error> {
    let url = crate::resolve_specifier(root, import_map, BINDER, "")?;
    let specifier = ModuleSpecifier::parse(&url).map_err(|e| Error::Engine(e.to_string()))?;
    let id = js
        .load_side_es_module(&specifier)
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    let evaluating = js.mod_evaluate(id);
    js.with_event_loop_promise(evaluating, PollEventLoopOptions::default())
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    let reply = js
        .execute_script("jsrex:internal/bind", call_source(&url, entry))
        .map_err(|e| Error::Engine(e.to_string()))?;
    let call = js.resolve(reply);
    let settled = js
        .with_event_loop_promise(call, PollEventLoopOptions::default())
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    deno_core::scope!(scope, js);
    v8::Local::new(scope, settled)
        .to_string(scope)
        .map(|text| text.to_rust_string_lossy(scope))
        .ok_or_else(|| Error::Bind("the binder returned no string".into()))
}

/// Call `bindEntry` with the entry namespace. The binder's URL is rendered as
/// a JSON string so any path it resolves to stays a literal.
fn call_source(url: &str, entry: &str) -> String {
    let url = js_string(url);
    format!(
        "(async () => {{\n  const {{ bindEntry }} = await import({url});\n  return JSON.stringify(await bindEntry({entry}));\n}})()"
    )
}

/// A field of the binder's JSON reply (`"true"`/`"false"` for booleans).
fn field(reply: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":");
    let rest = reply.get(reply.find(&needle)? + needle.len()..)?;
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let end = rest.find(['"', ',']).unwrap_or(rest.len());
    Some(rest[..end].to_string())
}
