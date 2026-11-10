use serde_json::Value;

use crate::{Arg, Ffi, FfiValue};

use super::text;

pub(super) fn parse_args(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| format!("ffi args: {error}"))
}

pub(super) fn build_args(value: &Value, ffi: &Ffi) -> Result<Vec<Arg>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "ffi args must be a JSON array".to_string())?;
    items.iter().map(|item| build_arg(item, ffi)).collect()
}

pub(super) fn build_arg(item: &Value, ffi: &Ffi) -> Result<Arg, String> {
    let tag = item
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(|| "ffi arg missing type tag".to_string())?;
    let value = item.get("v");
    match tag {
        "i32" => Ok(Arg::I32(i32_arg(value)?)),
        "i64" => Ok(Arg::I64(i64_arg(value)?)),
        "str" => Ok(Arg::Str(
            value.and_then(Value::as_str).unwrap_or("").to_string(),
        )),
        "ptr" => Ok(pointer_arg(value, ffi)?),
        other => Err(format!("ffi: unsupported argument type {other:?}")),
    }
}

pub(super) fn i32_arg(value: Option<&Value>) -> Result<i32, String> {
    value
        .and_then(Value::as_i64)
        .map(|value| value as i32)
        .ok_or_else(|| "ffi i32 arg".to_string())
}

pub(super) fn i64_arg(value: Option<&Value>) -> Result<i64, String> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| "ffi i64 arg must be a decimal string".to_string())?;
    text.parse().map_err(|_| format!("ffi i64 arg: {text:?}"))
}

pub(super) fn pointer_arg(value: Option<&Value>, ffi: &Ffi) -> Result<Arg, String> {
    let handle = value
        .and_then(Value::as_u64)
        .ok_or_else(|| "ffi ptr arg must be a handle".to_string())?;
    ffi.pointer_arg(handle).map_err(text)
}

pub(super) fn ffi_value_json(value: FfiValue) -> String {
    match value {
        FfiValue::I32(v) => format!("{{\"t\":\"i32\",\"v\":{v}}}"),
        FfiValue::I64(v) => format!("{{\"t\":\"i64\",\"v\":\"{v}\"}}"),
        FfiValue::Ptr(handle) => format!("{{\"t\":\"ptr\",\"v\":{handle}}}"),
        FfiValue::Void => "{\"t\":\"void\"}".to_string(),
    }
}

pub(super) fn drain_json(calls: &[(u64, Vec<FfiValue>)]) -> String {
    let mut out = String::from("[");
    for (index, (handle, values)) in calls.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!("{{\"cb\":{handle},\"args\":["));
        for (position, value) in values.iter().enumerate() {
            if position > 0 {
                out.push(',');
            }
            out.push_str(&ffi_value_json(*value));
        }
        out.push_str("]}");
    }
    out.push(']');
    out
}
