//! Loading `rt:` modules and bridging their ops into V8.
//!
//! `deno_core` bakes ops at `JsRuntime::new`, so modules load at startup from
//! `$JSREX_MODULES` or `<exe-dir>/modules`, never on `import`. Each declared op
//! becomes a real op with the module's original name; JS keeps calling
//! `core.op("op_*")`, and a module that is not installed simply has no op — the
//! existing `jsrex: unknown op` path is the whole missing-module behaviour. A
//! module whose platform libraries are absent (GUI stacks on a headless host) is
//! treated as unavailable and stays quiet unless `JSREX_MODULES_VERBOSE` is set.
//!
//! The slow path is generic by design: one callback decodes the JS arguments
//! into tagged args and reads a tagged `Out`, so moving an op into a module
//! needs no per-op V8 glue. `dispatch` drives a call, `value` converts between
//! V8 values and the ABI, and this file owns loading and deferred state.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use deno_core::v8;
use deno_core::{AccessorType, Extension, FastStaticString, OpDecl, OpMetadata};
use v8::fast_api::{CFunction, CFunctionInfo, Int64Representation, Type};

use rt_plugin::abi::{
    AsyncOpFn, Bytes, HostV1, Out, FAST_U32, FAST_U32_F64_F64, FAST_U32_U32, KIND_SHARED_BUFFER,
};
use rt_plugin::loader::{self, Plugin};
use rt_plugin::OpFn;

use crate::{Assets, Error, BUILD_ID, MODULE_ALLOWLIST};

mod dispatch;
mod value;

#[derive(Clone, Copy)]
struct Entry {
    func: OpFn,
    deferred: Option<AsyncOpFn>,
}

struct Completion {
    instance: u64,
    task: u64,
    kind: u32,
    num: f64,
    wide: u64,
    bytes: Vec<u8>,
}

thread_local! {
    static DISPATCH: RefCell<HashMap<&'static str, Entry>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<HashMap<u64, v8::Global<v8::PromiseResolver>>> = RefCell::new(HashMap::new());
}

/// Deferred work that has been handed to the host from a module thread. The
/// module's `Out` is copied when it arrives, so the module keeps its buffers.
static COMPLETIONS: Mutex<Vec<Completion>> = Mutex::new(Vec::new());

static NEXT_TASK: AtomicU64 = AtomicU64::new(1);
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static INSTANCE: Cell<u64> = const { Cell::new(0) };
    static BUS_MEMBER: Cell<Option<u64>> = const { Cell::new(None) };
    /// Ops awaiting completion on this runtime's thread. The loop keeps running
    /// while this is non-zero, and only this runtime may resolve its own.
    static WAITING: Cell<usize> = const { Cell::new(0) };
}

/// The bus member a module registered, if any. The loop waits on it exactly as
/// it waits on a core-owned membership.
pub(crate) fn bus_member() -> Option<rt_bus::MemberId> {
    BUS_MEMBER
        .with(Cell::get)
        .map(|member| member as rt_bus::MemberId)
}

fn set_bus_member(member: u64) {
    BUS_MEMBER.with(|slot| slot.set(Some(member)));
}

unsafe extern "C" fn set_bus_member_c(member: u64) {
    set_bus_member(member);
}

/// Give this runtime its own id. Called once per runtime, on its thread, before
/// any op can run.
pub(crate) fn begin_instance() {
    let id = NEXT_INSTANCE.fetch_add(1, Ordering::SeqCst);
    INSTANCE.with(|slot| slot.set(id));
}

fn instance() -> u64 {
    INSTANCE.with(Cell::get)
}

fn waiting_add() {
    WAITING.with(|waiting| waiting.set(waiting.get().saturating_add(1)));
}

fn waiting_done() {
    WAITING.with(|waiting| waiting.set(waiting.get().saturating_sub(1)));
}

fn waiting_count() -> usize {
    WAITING.with(Cell::get)
}

unsafe extern "C" fn instance_c() -> u64 {
    instance()
}

/// Build the module extension, or `None` when the installation has no modules.
pub(crate) fn extension(assets: Assets, dir: Option<PathBuf>) -> Result<Option<Extension>, Error> {
    let Some(dir) = dir.or_else(modules_dir) else {
        return Ok(None);
    };
    if !dir.is_dir() {
        return Ok(None);
    }
    let allow = allowlist(assets);
    // SAFETY: the directory is caller-chosen and every file is pinned by hash
    // and build id by the manifest. The allowlist is applied before `dlopen`.
    let loaded = unsafe { loader::load_dir(&dir, BUILD_ID, host(), allow.as_deref()) }
        .map_err(|error| Error::Module(error.to_string()))?;
    for reason in &loaded.skipped {
        report_once(&format!("jsrex module skipped: {reason}"));
    }
    if modules_verbose() {
        for reason in &loaded.unavailable {
            report_once(&format!("jsrex module unavailable: {reason}"));
        }
    }
    let plugins = loaded.plugins;
    if plugins.is_empty() {
        return Ok(None);
    }
    let ops = registers(&plugins)?;
    // A module's thread-local destructors run at thread exit; unloading its
    // library first would jump into unmapped code. A module is a
    // process-lifetime capability, so the library is never unloaded.
    for plugin in plugins {
        std::mem::forget(plugin);
    }
    Ok(Some(Extension {
        name: "jsrex_modules",
        ops: std::borrow::Cow::Owned(ops),
        ..Default::default()
    }))
}

fn modules_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("JSREX_MODULES") {
        return Some(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("modules"))
}

/// Every runtime (the entry and each app worker) builds its own extension; a
/// skip is a property of the installation, so print each distinct line once.
fn report_once(line: &str) {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut seen) = seen.lock() {
        if seen.insert(line.to_string()) {
            eprintln!("{line}");
        }
    }
}

/// A headless host simply has no GUI libraries; the module is unavailable, not
/// broken. Set `JSREX_MODULES_VERBOSE=1` to see those entries too.
fn modules_verbose() -> bool {
    std::env::var_os("JSREX_MODULES_VERBOSE").is_some()
}

fn allowlist(assets: Assets) -> Option<Vec<String>> {
    assets.source(MODULE_ALLOWLIST).map(|text| {
        text.lines()
            .map(str::trim)
            .filter(|line| line.starts_with("rt:"))
            .map(str::to_string)
            .collect()
    })
}

fn host() -> *const HostV1 {
    static HOST: OnceLock<HostV1> = OnceLock::new();
    HOST.get_or_init(|| HostV1 {
        abi: rt_plugin::ABI_VERSION,
        log: Some(log),
        complete: Some(complete),
        instance: Some(instance_c),
        set_bus_member: Some(set_bus_member_c),
    })
}

unsafe extern "C" fn log(level: u32, message: Bytes) {
    // SAFETY: the host passes initialised bytes that live for the call.
    let message = unsafe { message.as_str() };
    eprintln!("jsrex module [{level}]: {message}");
}

unsafe extern "C" fn complete(instance: u64, task: u64, out: *const Out) {
    // SAFETY: the module passes a live `Out`; it keeps ownership of any buffer.
    let Some(out) = (unsafe { out.as_ref() }) else {
        return;
    };
    // SAFETY: same `Out`; the bytes are copied before the module reuses them.
    let bytes = unsafe { out.bytes.as_slice() }.to_vec();
    let mut queue = COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    queue.push(Completion {
        instance,
        task,
        kind: out.kind,
        num: out.num,
        wide: out.wide,
        bytes,
    });
}

fn registers(plugins: &[Plugin]) -> Result<Vec<OpDecl>, Error> {
    validate(plugins, builtin_ops())?;
    Ok(install(plugins))
}

fn builtin_ops() -> &'static HashSet<&'static str> {
    static BUILTIN: OnceLock<HashSet<&'static str>> = OnceLock::new();
    BUILTIN.get_or_init(|| {
        super::extensions::compose(Vec::new(), None)
            .into_iter()
            .flat_map(|extension| extension.ops.into_owned())
            .map(|op| op.name)
            .collect()
    })
}

/// Reject a name before any V8 registration: `deno_core` panics on a collision.
fn validate(plugins: &[Plugin], reserved: &HashSet<&str>) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for op in plugins.iter().flat_map(|plugin| &plugin.ops) {
        if reserved.contains(op.name.as_str()) || !seen.insert(op.name.as_str()) {
            return Err(Error::Module(format!("duplicate op `{}`", op.name)));
        }
    }
    Ok(())
}

fn install(plugins: &[Plugin]) -> Vec<OpDecl> {
    let mut decls = Vec::new();
    DISPATCH.with(|dispatch| {
        let mut dispatch = dispatch.borrow_mut();
        for plugin in plugins {
            for op in &plugin.ops {
                let name: &'static str = Box::leak(op.name.clone().into_boxed_str());
                dispatch.insert(
                    name,
                    Entry {
                        func: op.func,
                        deferred: op.deferred,
                    },
                );
                decls.push(declaration(
                    name,
                    op.fast,
                    op.fast_sig,
                    op.deferred.is_some(),
                ));
            }
        }
    });
    decls
}

fn declaration(name: &'static str, fast: *const (), fast_sig: u32, deferred: bool) -> OpDecl {
    let constant = Box::leak(Box::new(FastStaticString::create_external_onebyte_const(
        name.as_bytes(),
    )));
    let fast = fast_function(fast, fast_sig);
    let (slow, slow_impl) = if deferred {
        (
            dispatch::plugin_deferred as _,
            dispatch::plugin_deferred_impl as _,
        )
    } else {
        (dispatch::plugin_slow as _, dispatch::plugin_slow_impl as _)
    };
    OpDecl::new_internal_op2(
        (name, FastStaticString::new(constant)),
        false,
        false,
        false,
        0,
        false,
        false,
        slow,
        slow_impl,
        AccessorType::None,
        fast,
        fast,
        OpMetadata::default(),
    )
}

fn fast_function(pointer: *const (), signature: u32) -> Option<CFunction> {
    if pointer.is_null() {
        return None;
    }
    let (result, arguments): (Type, &[Type]) = match signature {
        FAST_U32_U32 => (Type::Uint32, &[Type::V8Value, Type::Int32, Type::Int32]),
        FAST_U32_F64_F64 => (Type::Float64, &[Type::V8Value, Type::Int32, Type::Float64]),
        FAST_U32 => (Type::Uint32, &[Type::V8Value, Type::Int32]),
        _ => return None,
    };
    let arguments: &'static [v8::fast_api::CTypeInfo] = Box::leak(
        arguments
            .iter()
            .map(|kind| kind.as_info())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let info = Box::leak(Box::new(CFunctionInfo::new(
        result.as_info(),
        arguments,
        Int64Representation::BigInt,
    )));
    Some(CFunction::new(pointer.cast(), info))
}

/// Resolve or reject every completed deferred op. Called once per tick by
/// `op_core_tasks`, which the driving loop runs before it flushes effects.
pub(crate) fn drain(scope: &mut v8::PinScope) {
    for done in take_local() {
        let resolver = PENDING.with(|pending| pending.borrow_mut().remove(&done.task));
        let Some(resolver) = resolver else {
            continue;
        };
        waiting_done();
        resolve(scope, resolver, &done);
    }
}

/// Take only this runtime's completions. Foreign entries stay queued for the
/// runtime that owns them, so `serve({ threads })` cannot steal a promise.
fn take_local() -> Vec<Completion> {
    let current = instance();
    let mut mine = Vec::new();
    let mut queue = COMPLETIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    queue.retain_mut(|done| {
        if done.instance != current {
            return true;
        }
        mine.push(Completion {
            instance: done.instance,
            task: done.task,
            kind: done.kind,
            num: done.num,
            wide: done.wide,
            bytes: std::mem::take(&mut done.bytes),
        });
        false
    });
    mine
}

fn resolve(scope: &mut v8::PinScope, resolver: v8::Global<v8::PromiseResolver>, done: &Completion) {
    // SAFETY: the resolver was created in this runtime's isolate and removed
    // from PENDING while `scope` is still active on that same isolate.
    #[allow(unused_unsafe)]
    let resolver = unsafe { resolver.open(scope) };
    // A deferred `KIND_SHARED_BUFFER` only carries the copied bytes; the module's
    // mapping is gone, so wrapping that copy would alias freed memory.
    if done.kind == KIND_SHARED_BUFFER {
        reject(scope, resolver, "deferred shared buffer is unsupported");
        return;
    }
    let out = Out {
        kind: done.kind,
        num: done.num,
        wide: done.wide,
        bytes: Bytes::from_slice(&done.bytes),
    };
    match value::to_value(scope, &out) {
        Ok(value) => {
            let value = value.unwrap_or_else(|| v8::undefined(scope).into());
            resolver.resolve(scope, value);
        }
        Err(message) => reject(scope, resolver, &message),
    }
}

fn reject(scope: &mut v8::PinScope, resolver: &v8::PromiseResolver, message: &str) {
    let text = value::string(scope, message).unwrap_or_else(|| v8::String::empty(scope));
    let exception = v8::Exception::error(scope, text);
    resolver.reject(scope, exception);
}

/// Whether any deferred op is still outstanding on this runtime's thread. The
/// loop must keep running while this is true, even with nothing pinned and the
/// reactor idle.
pub(crate) fn has_pending() -> bool {
    waiting_count() > 0
}
