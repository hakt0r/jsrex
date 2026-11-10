use deno_core::v8;

use rt_plugin::abi::{
    Arg, Bytes, Out, KIND_BOOL, KIND_BYTES, KIND_ERROR, KIND_F64, KIND_JSON, KIND_SHARED_BUFFER,
    KIND_STR, KIND_U32, KIND_U64, KIND_UNIT,
};

pub(super) fn decode(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
    owned: &mut Vec<String>,
) -> Arg {
    if value.is_string() {
        return text(KIND_STR, value.to_rust_string_lossy(scope), owned);
    }
    if value.is_big_int() {
        // SAFETY: `is_big_int` guarantees the representation.
        let (raw, _) = unsafe { v8::Local::<v8::BigInt>::cast_unchecked(value) }.u64_value();
        return wide(KIND_U64, raw);
    }
    if value.is_boolean() {
        return number(
            KIND_BOOL,
            if value.boolean_value(scope) { 1.0 } else { 0.0 },
        );
    }
    if value.is_uint32() {
        let value = value.uint32_value(scope).unwrap_or(0);
        return number(KIND_U32, value as f64);
    }
    if value.is_number() {
        return number(KIND_F64, value.number_value(scope).unwrap_or(0.0));
    }
    if value.is_array_buffer_view() {
        // SAFETY: `is_array_buffer_view` guarantees the representation, and the
        // value is on the stack for the whole call, so the bytes stay mapped.
        let view = unsafe { v8::Local::<v8::ArrayBufferView>::cast_unchecked(value) };
        return borrowed(view.data() as *const u8, view.byte_length());
    }
    if value.is_array_buffer() {
        // SAFETY: `is_array_buffer` guarantees the representation; same
        // lifetime argument as the view above.
        let array = unsafe { v8::Local::<v8::ArrayBuffer>::cast_unchecked(value) };
        let data = array.data();
        let ptr = data.map_or(std::ptr::null(), |data| data.as_ptr() as *const u8);
        return borrowed(ptr, array.byte_length());
    }
    if value.is_null() || value.is_undefined() {
        return number(KIND_UNIT, 0.0);
    }
    match v8::json::stringify(scope, value) {
        Some(text_value) => text(KIND_JSON, text_value.to_rust_string_lossy(scope), owned),
        None => number(KIND_UNIT, 0.0),
    }
}

/// Borrow a JS buffer's backing store: the value is on the stack for the whole
/// call, so the bytes stay valid until the module returns.
fn borrowed(ptr: *const u8, len: usize) -> Arg {
    Arg {
        kind: KIND_BYTES,
        num: 0.0,
        wide: 0,
        bytes: Bytes { ptr, len },
    }
}

fn text(kind: u32, value: String, owned: &mut Vec<String>) -> Arg {
    owned.push(value);
    let bytes = owned
        .last()
        .map_or(Bytes::EMPTY, |value| Bytes::from_slice(value.as_bytes()));
    Arg {
        kind,
        num: 0.0,
        wide: 0,
        bytes,
    }
}

fn number(kind: u32, num: f64) -> Arg {
    Arg {
        kind,
        num,
        wide: 0,
        bytes: Bytes::EMPTY,
    }
}

fn wide(kind: u32, value: u64) -> Arg {
    Arg {
        kind,
        num: value as f64,
        wide: value,
        bytes: Bytes::EMPTY,
    }
}

pub(super) fn write(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, out: Out) -> usize {
    match to_value(scope, &out) {
        Ok(Some(value)) => {
            rv.set(value);
            0
        }
        Ok(None) => 0,
        Err(message) => {
            throw(scope, &message);
            1
        }
    }
}

/// What a module returned, as a V8 value. `None` means `undefined`.
pub(super) fn to_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    out: &Out,
) -> Result<Option<v8::Local<'s, v8::Value>>, String> {
    match out.kind {
        // SAFETY: the module's scratch lives until the host has read it.
        KIND_ERROR => Err(unsafe { out.bytes.as_str() }.to_string()),
        KIND_STR => {
            // SAFETY: same scratch contract as `KIND_ERROR`.
            let text = unsafe { out.bytes.as_str() };
            match string(scope, text) {
                Some(value) => Ok(Some(value.into())),
                None => Err("module returned an invalid string".to_string()),
            }
        }
        KIND_JSON => {
            // SAFETY: same scratch contract as `KIND_ERROR`.
            let json = unsafe { out.bytes.as_str() };
            match string(scope, json).and_then(|text| v8::json::parse(scope, text)) {
                Some(value) => Ok(Some(value)),
                None => Err("module returned invalid JSON".to_string()),
            }
        }
        KIND_BOOL => Ok(Some(v8::Boolean::new(scope, out.num != 0.0).into())),
        KIND_U32 => Ok(Some(
            v8::Integer::new_from_unsigned(scope, out.num as u32).into(),
        )),
        KIND_F64 => Ok(Some(v8::Number::new(scope, out.num).into())),
        KIND_U64 => Ok(Some(big_integer(scope, out).into())),
        // SAFETY: same scratch contract as `KIND_ERROR`.
        KIND_BYTES => match bytes_to_array(scope, unsafe { out.bytes.as_slice() }) {
            Some(view) => Ok(Some(view.into())),
            None => Err("module returned a buffer V8 would not allocate".to_string()),
        },
        KIND_SHARED_BUFFER => match shared_buffer(scope, out.bytes) {
            Some(value) => Ok(Some(value.into())),
            None => Err("module returned a shared buffer V8 would not map".to_string()),
        },
        _ => Ok(None),
    }
}

fn big_integer<'s>(scope: &mut v8::PinScope<'s, '_>, out: &Out) -> v8::Local<'s, v8::BigInt> {
    let value = if out.wide == 0 && out.num != 0.0 {
        out.num as u64
    } else {
        out.wide
    };
    v8::BigInt::new_from_u64(scope, value)
}

/// Wrap memory the module owns for the life of the process. No copy, and no
/// deleter: the module keeps ownership of the mapping.
fn shared_buffer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Bytes,
) -> Option<v8::Local<'s, v8::SharedArrayBuffer>> {
    if bytes.ptr.is_null() || bytes.len == 0 {
        return None;
    }
    // SAFETY: the module guarantees the region outlives every view; the deleter
    // does nothing because the memory is not V8's.
    let unique = unsafe {
        v8::SharedArrayBuffer::new_backing_store_from_ptr(
            bytes.ptr.cast_mut().cast(),
            bytes.len,
            no_delete,
            std::ptr::null_mut(),
        )
    };
    let store = v8::SharedRef::from(unique);
    Some(v8::SharedArrayBuffer::with_backing_store(scope, &store))
}

unsafe extern "C" fn no_delete(
    _data: *mut std::ffi::c_void,
    _len: usize,
    _ctx: *mut std::ffi::c_void,
) {
}

/// One copy, the same as a native op returning `Vec<u8>`. Zero-copy results need
/// the arena view service (module plan, tier 3).
fn bytes_to_array<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    data: &[u8],
) -> Option<v8::Local<'s, v8::Uint8Array>> {
    let buffer = v8::ArrayBuffer::new(scope, data.len());
    if let Some(target) = buffer.data() {
        // SAFETY: `target` is the buffer's allocation and `data.len()` bytes fit.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), target.as_ptr().cast::<u8>(), data.len())
        };
    }
    v8::Uint8Array::new(scope, buffer, 0, data.len())
}

pub(super) fn string<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: &str,
) -> Option<v8::Local<'s, v8::String>> {
    v8::String::new_from_utf8(scope, value.as_bytes(), v8::NewStringType::Normal)
}

pub(super) fn throw(scope: &mut v8::PinScope, message: &str) {
    if let Some(text) = string(scope, message) {
        let exception = v8::Exception::error(scope, text);
        scope.throw_exception(exception);
    }
}
