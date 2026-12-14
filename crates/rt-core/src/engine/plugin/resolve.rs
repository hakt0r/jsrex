use super::*;

pub(crate) fn resolve(scope: &mut v8::PinScope, resolver: v8::Global<v8::PromiseResolver>, done: &Completion) {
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


pub(crate) fn reject(scope: &mut v8::PinScope, resolver: &v8::PromiseResolver, message: &str) {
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
