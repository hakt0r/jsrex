//! Built-in `deno_core` extension composition.
//!
//! Every API crate below `rt-core` exposes plain-Rust code plus an extension
//! whose `op_*` names it owns (CONTRACTS §2). This module is the one place that
//! turns those extensions into the runtime's list, in registration order. The
//! heavy features append their extension only when enabled, so a headless build
//! never references GPU/audio symbols.
use deno_core::Extension;

use super::ops::web::jsrex_web;
use super::ops::{
    jsrex_async, jsrex_cells, jsrex_core, jsrex_http, jsrex_io, jsrex_net, jsrex_os, jsrex_quic,
    jsrex_test,
};

/// The runtime's extension list, with any caller-supplied and module
/// extensions appended.
pub(crate) fn compose(extra: Vec<Extension>, modules: Option<Extension>) -> Vec<Extension> {
    let mut all = builtin();
    all.extend(extra);
    all.extend(modules);
    all
}

fn builtin() -> Vec<Extension> {
    let mut all = vec![
        jsrex_web::init(),
        jsrex_core::init(),
        jsrex_cells::init(),
        jsrex_net::init(),
        jsrex_http::init(),
        jsrex_quic::init(),
        jsrex_io::init(),
        jsrex_os::init(),
        jsrex_async::init(),
        jsrex_test::init(),
    ];
    push_optional(&mut all);
    all
}

fn push_optional(_all: &mut Vec<Extension>) {
    #[cfg(feature = "stun")]
    _all.push(super::ops::jsrex_stun::init());
}
