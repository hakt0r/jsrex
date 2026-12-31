use super::*;
use std::path::Path;

fn root() -> &'static Path {
    Path::new("/repo")
}

#[test]
fn engine_pins_are_exact() {
    assert!(ENGINE_PIN.starts_with('='), "engine pin must be exact");
    assert!(V8_PIN.starts_with('='), "v8 pin must be exact");
}

#[test]
fn frozen_drain_op_names_match_the_base_crates() {
    // rt-core registers the ops by these exact names (the `#[op2]` fn name
    // is the JS-visible name); if a base crate renames one, this fails
    // loudly instead of the engine silently registering nothing.
    assert_eq!(rt_signals::ops::OP_DRAIN, "op_sig_drain");
    assert_eq!(rt_ring::ops::OP_DRAIN, "op_ring_drain");
    assert_eq!(rt_ring::ops::OP_WAIT_FD, "op_ring_wait_fd");
    for op in rt_ring::ops::ALL {
        assert!(!op.contains("poll"), "ring op must say drain: {op}");
    }
}

#[test]
fn rt_scheme_resolves() {
    assert_eq!(module_path("rt:signals"), Some("js/rt/signals.js"));
    assert_eq!(module_path("rt:bus"), Some("js/rt/bus.js"));
    assert_eq!(module_path("rt:pubsub"), Some("js/rt/pubsub.js"));
    assert_eq!(module_path("rt:cells"), Some("js/rt/cells.js"));
    assert_eq!(module_path("rt:cloud"), Some("js/rt/cloud.js"));
    assert_eq!(module_path("rt:apps"), Some("js/rt/apps.js"));
    assert_eq!(module_path("rt:deploy"), Some("js/rt/deploy.js"));
    assert_eq!(module_path("rt:gateway"), Some("js/rt/gateway.js"));
    assert_eq!(module_path("rt:std"), Some("js/rt/std.js"));
    // Every API track maps to its own `js/rt/<track>.js` (contracts.md §3).
    assert_eq!(module_path("rt:net"), Some("js/rt/net.js"));
    assert_eq!(module_path("rt:http"), Some("js/rt/http.js"));
    assert_eq!(module_path("rt:quic"), Some("js/rt/quic.js"));
    assert_eq!(module_path("rt:io"), Some("js/rt/io.js"));
    assert_eq!(module_path("rt:secrets"), Some("js/rt/secrets.js"));
    assert_eq!(module_path("rt:auth"), Some("js/rt/auth.js"));
    assert_eq!(module_path("rt:systemd"), Some("js/rt/systemd.js"));
    assert_eq!(module_path("rt:os"), Some("js/rt/os.js"));
    assert_eq!(module_path("rt:desktop"), Some("js/rt/desktop.js"));
    assert_eq!(module_path("rt:x11"), Some("js/rt/x11.js"));
    assert_eq!(module_path("rt:x11/wire.js"), Some("js/rt/x11/wire.js"));
    assert_eq!(module_path("rt:x11/server"), Some("js/rt/x11/server.js"));
    assert_eq!(
        module_path("rt:x11/server/connection.js"),
        Some("js/rt/x11/server/connection.js")
    );
    assert_eq!(
        module_path("rt:x11/server/dispatch.js"),
        Some("js/rt/x11/server/dispatch.js")
    );
    assert_eq!(
        module_path("rt:x11/server/state.js"),
        Some("js/rt/x11/server/state.js")
    );
    assert_eq!(
        module_path("rt:x11/server/resources.js"),
        Some("js/rt/x11/server/resources.js")
    );
    assert_eq!(
        module_path("rt:x11/server/windows.js"),
        Some("js/rt/x11/server/windows.js")
    );
    assert_eq!(
        module_path("rt:x11/server/extensions.js"),
        Some("js/rt/x11/server/extensions.js")
    );
    assert_eq!(
        module_path("rt:x11/server/core/index.js"),
        Some("js/rt/x11/server/core/index.js")
    );
    assert_eq!(
        module_path("rt:x11/server/core/windows.js"),
        Some("js/rt/x11/server/core/windows.js")
    );
    assert_eq!(
        module_path("rt:x11/server/core/pointer-focus.js"),
        Some("js/rt/x11/server/core/pointer-focus.js")
    );
    assert_eq!(
        module_path("rt:x11/server/ctx.js"),
        Some("js/rt/x11/server/ctx.js")
    );
    assert_eq!(
        module_path("rt:x11/server/protocol/opcodes.js"),
        Some("js/rt/x11/server/protocol/opcodes.js")
    );
    assert_eq!(
        module_path("rt:x11/server/protocol/setup.js"),
        Some("js/rt/x11/server/protocol/setup.js")
    );
    assert_eq!(
        module_path("rt:x11/server/ext/index.js"),
        Some("js/rt/x11/server/ext/index.js")
    );
    assert_eq!(
        module_path("rt:x11/server/ext/dri3.js"),
        Some("js/rt/x11/server/ext/dri3.js")
    );
    assert_eq!(
        module_path("rt:x11/server/ext/render-paint.js"),
        Some("js/rt/x11/server/ext/render-paint.js")
    );
    assert_eq!(
        module_path("rt:x11/server/ext/xinput.js"),
        Some("js/rt/x11/server/ext/xinput.js")
    );
    assert_eq!(module_path("rt:async"), Some("js/rt/async.js"));
    assert_eq!(module_path("rt:workers"), Some("js/rt/workers.js"));
    assert_eq!(module_path("rt:ffi"), Some("js/rt/ffi.js"));
    assert_eq!(module_path("rt:ui"), Some("js/rt/ui.js"));
    assert_eq!(module_path("rt:ui/gpui"), Some("js/rt/ui/gpui.js"));
    assert_eq!(
        module_path("rt:ui/webview"),
        Some("js/rt/ui/webview_window.js")
    );
    assert_eq!(module_path("rt:gpui"), Some("js/rt/gpui.js"));
    assert_eq!(module_path("rt:gfx"), Some("js/rt/gfx.js"));
    assert_eq!(module_path("rt:dev"), Some("js/rt/dev.js"));
    assert_eq!(module_path("rt:service"), Some("js/rt/service.js"));
    assert_eq!(module_path("rt:acme"), Some("js/rt/acme.js"));
    assert_eq!(module_path("rt:repl"), Some("js/rt/repl.js"));
    assert_eq!(module_path("test:runner"), Some("js/rt/test/runner.js"));
    assert_eq!(module_path("rt:nope"), None);
}

#[test]
fn rt_specifier_resolves_to_file_url() {
    let map = ImportMap::new();
    assert_eq!(
        resolve_specifier(root(), &map, "rt:signals", "").unwrap(),
        "file:///repo/js/rt/signals.js"
    );
    assert_eq!(
        resolve_specifier(root(), &map, "rt:std", "").unwrap(),
        "file:///repo/js/rt/std.js"
    );
    assert_eq!(
        resolve_specifier(root(), &map, "rt:nope", ""),
        Err(ResolveError::UnknownRtSpecifier("rt:nope".to_string()))
    );
}

#[test]
fn absolute_urls_pass_through() {
    let map = ImportMap::new();
    assert_eq!(
        resolve_specifier(root(), &map, "https://example.com/a.js", "").unwrap(),
        "https://example.com/a.js"
    );
    assert_eq!(
        resolve_specifier(root(), &map, "data:text/javascript,1", "").unwrap(),
        "data:text/javascript,1"
    );
}

#[test]
fn import_map_exact_and_prefix() {
    let mut map = ImportMap::new();
    map.insert("lodash", "https://cdn.example/lodash.js");
    map.insert("std/", "https://cdn.example/std/");

    assert_eq!(
        resolve_specifier(root(), &map, "lodash", "").unwrap(),
        "https://cdn.example/lodash.js"
    );
    assert_eq!(
        resolve_specifier(root(), &map, "std/foo.js", "").unwrap(),
        "https://cdn.example/std/foo.js"
    );
    // A prefix entry must not swallow an unrelated specifier. (With a
    // referrer present, an unmapped bare specifier is an error; with an
    // empty referrer it is a root-relative main module, tested elsewhere.)
    assert_eq!(
        resolve_specifier(root(), &map, "other/x.js", "file:///repo/js/rt/std.js"),
        Err(ResolveError::UnknownBareSpecifier("other/x.js".to_string()))
    );
}

#[test]
fn relative_specifiers_resolve_against_referrer() {
    let map = ImportMap::new();
    let base = "file:///repo/js/rt/std.js";

    assert_eq!(
        resolve_specifier(root(), &map, "./signals.js", base).unwrap(),
        "file:///repo/js/rt/signals.js"
    );
    assert_eq!(
        resolve_specifier(
            root(),
            &map,
            "../../vendor/signals-core/signals-core.mjs",
            base
        )
        .unwrap(),
        "file:///repo/vendor/signals-core/signals-core.mjs"
    );
    // A bare specifier with a referrer is an error.
    assert_eq!(
        resolve_specifier(root(), &map, "nope", base),
        Err(ResolveError::UnknownBareSpecifier("nope".to_string()))
    );
}

#[test]
fn main_path_is_root_relative() {
    let map = ImportMap::new();
    assert_eq!(
        resolve_specifier(root(), &map, "js/test/signals.smoke.js", "").unwrap(),
        "file:///repo/js/test/signals.smoke.js"
    );
}

#[test]
fn one_drain_yields_one_batch() {
    let mut signals = rt_signals::Signals::new();
    let cell = signals.alloc(0u32);
    signals.set(cell, 1u32);
    signals.set(cell, 2u32);
    // A source may also push directly into the buffer.
    signals.buffer().push(rt_signals::Update {
        cell: 7,
        version: 1,
    });

    let batch = poll_drain(&mut signals);
    assert_eq!(batch.len(), 3, "one drain yields the whole tick's batch");
    assert_eq!(batch[0], rt_signals::Update { cell, version: 1 });
    assert_eq!(batch[1], rt_signals::Update { cell, version: 2 });
    assert_eq!(
        batch[2],
        rt_signals::Update {
            cell: 7,
            version: 1
        }
    );

    assert!(
        poll_drain(&mut signals).is_empty(),
        "a second drain in the same tick yields nothing"
    );
}

#[cfg(not(feature = "engine-core"))]
#[test]
fn stub_runtime_surface() {
    let rt = Runtime::new("/repo");
    assert_eq!(rt.root(), Path::new("/repo"));
    assert_eq!(rt.resolve("rt:std").unwrap(), "file:///repo/js/rt/std.js");
    assert!(matches!(
        Runtime::new("/repo").run("rt:std"),
        Err(Error::EngineDisabled)
    ));
}
