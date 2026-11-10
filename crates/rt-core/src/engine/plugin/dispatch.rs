use std::sync::atomic::Ordering;

use deno_core::v8;

use rt_plugin::abi::{Bytes, Out, KIND_UNIT};

use super::value::{self, decode, write};
use super::{waiting_add, Entry, DISPATCH, NEXT_TASK, PENDING};

pub(super) unsafe extern "C" fn plugin_slow(info: *const v8::FunctionCallbackInfo) {
    // SAFETY: V8 passes a live callback info for the duration of the call.
    let info = unsafe { &*info };
    dispatch(info);
}

pub(super) fn plugin_slow_impl(info: *const v8::FunctionCallbackInfo) -> usize {
    // SAFETY: same contract as `plugin_slow`.
    let info = unsafe { &*info };
    dispatch(info)
}

pub(super) unsafe extern "C" fn plugin_deferred(info: *const v8::FunctionCallbackInfo) {
    // SAFETY: V8 passes a live callback info for the duration of the call.
    let info = unsafe { &*info };
    deferred_dispatch(info);
}

pub(super) fn plugin_deferred_impl(info: *const v8::FunctionCallbackInfo) -> usize {
    // SAFETY: same contract as `plugin_deferred`.
    let info = unsafe { &*info };
    deferred_dispatch(info)
}

/// Start a deferred op: register the promise, hand the module its task id, and
/// return immediately. The module calls `HostV1::complete` when it is done.
fn deferred_dispatch(info: &v8::FunctionCallbackInfo) -> usize {
    let parts = info.get_parts();
    let mut return_value = parts.return_value;
    let arguments = v8::FunctionCallbackArguments::from_function_callback_info_parts(info, &parts);
    // SAFETY: deno_core stores an External pointing at the live OpCtx as
    // the callback data of every op.
    let opctx = unsafe {
        &*(v8::Local::<v8::External>::cast_unchecked(arguments.data()).value()
            as *const deno_core::_ops::OpCtx)
    };
    // SAFETY: the callback is active, so entering its scope is valid.
    let scope = std::pin::pin!(unsafe { v8::CallbackScope::new(info) });
    let mut scope = scope.init();
    let Some(entry) = lookup(opctx.decl().name) else {
        value::throw(&mut scope, "module op is no longer registered");
        return 1;
    };
    let Some(func) = entry.deferred else {
        value::throw(&mut scope, "module op is not deferred");
        return 1;
    };
    let Some(resolver) = v8::PromiseResolver::new(&scope) else {
        value::throw(&mut scope, "cannot create a promise for the module op");
        return 1;
    };
    return_value.set(resolver.get_promise(&scope).into());
    let task = NEXT_TASK.fetch_add(1, Ordering::SeqCst);
    let global = v8::Global::new(&scope, resolver);
    PENDING.with(|pending| pending.borrow_mut().insert(task, global));
    waiting_add();
    let mut owned = Vec::new();
    let mut raw = Vec::with_capacity(arguments.length().max(0) as usize);
    for index in 0..arguments.length() {
        raw.push(decode(&mut scope, arguments.get(index), &mut owned));
    }
    // SAFETY: the module is pinned to this build and the task id is opaque to it.
    unsafe { func(raw.as_ptr(), raw.len(), task) };
    0
}

fn dispatch(info: &v8::FunctionCallbackInfo) -> usize {
    let parts = info.get_parts();
    let mut return_value = parts.return_value;
    let arguments = v8::FunctionCallbackArguments::from_function_callback_info_parts(info, &parts);
    // SAFETY: deno_core stores an External pointing at the live OpCtx as
    // the callback data of every op.
    let opctx = unsafe {
        &*(v8::Local::<v8::External>::cast_unchecked(arguments.data()).value()
            as *const deno_core::_ops::OpCtx)
    };
    // SAFETY: the callback is active, so entering its scope is valid.
    let scope = std::pin::pin!(unsafe { v8::CallbackScope::new(info) });
    let mut scope = scope.init();
    let Some(entry) = lookup(opctx.decl().name) else {
        value::throw(&mut scope, "module op is no longer registered");
        return 1;
    };
    let func = entry.func;
    let mut owned = Vec::new();
    let mut raw = Vec::with_capacity(arguments.length().max(0) as usize);
    for index in 0..arguments.length() {
        raw.push(decode(&mut scope, arguments.get(index), &mut owned));
    }
    let mut out = Out {
        kind: KIND_UNIT,
        num: 0.0,
        wide: 0,
        bytes: Bytes::EMPTY,
    };
    // SAFETY: the module is pinned to this exact build, and `out` is a local
    // that stays alive for the call; the callee copies, never retains, it.
    unsafe { func(raw.as_ptr(), raw.len(), &mut out) };
    write(&mut scope, &mut return_value, out)
}

fn lookup(name: &str) -> Option<Entry> {
    DISPATCH.with(|dispatch| dispatch.borrow().get(name).copied())
}
