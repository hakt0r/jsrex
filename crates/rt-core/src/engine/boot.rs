use std::path::Path;

use crate::ImportMap;

/// Bootstrap: the single classic script `deno_core` runs once, before the user's
/// entry module. It is the concatenation of `js/rt/boot.js` — the `core.op`
/// bridge, arena views, the batch-per-drain loop glue, console and timers — and
/// every `js/rt/web*` fragment (the Web globals). The `core.op` bridge is the
/// single JS↔native seam (`contracts.md` §3); it also intercepts `op_sig_watch`
/// so reactive resources register their `cellId → signal` binding with
/// `__applyBatch`.
///
/// The fragments are self-contained `installX(globalThis)` script fragments, so
/// they run at the script's top level, after the bridge the boot fragment
/// installs; order matters only where one fragment extends another's globals.
pub(crate) const BOOTSTRAP_JS: &str = concat!(
    include_str!("../../../../js/rt/boot.js"),
    "\n",
    include_str!("../../../../js/rt/web/console.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom-exception.js"),
    "\n",
    include_str!("../../../../js/rt/web/events.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/selector.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/selector-match.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/html.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/node.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/element.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/template.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom/parser.js"),
    "\n",
    include_str!("../../../../js/rt/web/dom.js"),
    "\n",
    include_str!("../../../../js/rt/web.js"),
    "\n",
    include_str!("../../../../js/rt/web/wasm.js"),
    "\n",
    include_str!("../../../../js/rt/web/clone.js"),
    "\n",
    include_str!("../../../../js/rt/web/performance-observer.js"),
    "\n",
    include_str!("../../../../js/rt/web/message.js"),
    "\n",
    include_str!("../../../../js/rt/web/locks.js"),
    "\n",
    include_str!("../../../../js/rt/web/gpu-device.js"),
    "\n",
    include_str!("../../../../js/rt/web/gpu.js"),
    "\n",
    include_str!("../../../../js/rt/web/audio.js"),
    "\n",
    include_str!("../../../../js/rt/web/der.js"),
    "\n",
    include_str!("../../../../js/rt/web/keys.js"),
    "\n",
    include_str!("../../../../js/rt/web/crypto-keys.js"),
    "\n",
    include_str!("../../../../js/rt/web/url.js"),
    "\n",
    include_str!("../../../../js/rt/web/url-pattern-syntax.js"),
    "\n",
    include_str!("../../../../js/rt/web/url-pattern.js"),
    "\n",
    include_str!("../../../../js/rt/web/blob.js"),
    "\n",
    include_str!("../../../../js/rt/web/image.js"),
    "\n",
    include_str!("../../../../js/rt/web/object-url.js"),
    "\n",
    include_str!("../../../../js/rt/web/file-reader.js"),
    "\n",
    include_str!("../../../../js/rt/web/form-data.js"),
    "\n",
    include_str!("../../../../js/rt/web/crypto.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/helpers.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/readable.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/byob.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/byob-reader.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/writable.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/transform.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/tee.js"),
    "\n",
    include_str!("../../../../js/rt/web/streams/pipe.js"),
    "\n",
    include_str!("../../../../js/rt/web/compression.js"),
    "\n",
    include_str!("../../../../js/rt/web/storage.js"),
    "\n",
);

/// Publish the Web-standard module globals (`fetch`, `Request`, `Response`,
/// `Headers`, `WebSocket`, `EventSource`) before anything user-authored runs.
pub(crate) async fn install_globals(
    js: &mut deno_core::JsRuntime,
    root: &Path,
    import_map: &ImportMap,
) -> Result<(), crate::Error> {
    let url = crate::resolve_specifier(root, import_map, "rt:global", "")?;
    let specifier =
        deno_core::ModuleSpecifier::parse(&url).map_err(|e| crate::Error::Engine(e.to_string()))?;
    let id = js
        .load_side_es_module(&specifier)
        .await
        .map_err(|e| crate::Error::Engine(e.to_string()))?;
    let evaluate = js.mod_evaluate(id);
    js.run_event_loop(deno_core::PollEventLoopOptions::default())
        .await
        .map_err(|e| crate::Error::Engine(e.to_string()))?;
    evaluate
        .await
        .map_err(|e| crate::Error::Engine(e.to_string()))?;
    Ok(())
}
