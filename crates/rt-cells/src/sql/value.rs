use std::io;

use rusqlite::types::{Value, ValueRef};

use super::record::invalid;
use super::types::SqlValue;

pub(crate) fn to_rusqlite(value: &SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Int(value) => Value::Integer(*value),
        SqlValue::Real(value) => Value::Real(*value),
        SqlValue::Text(value) => Value::Text(value.clone()),
        SqlValue::Blob(value) => Value::Blob(value.clone()),
    }
}

pub(crate) fn to_values(params: &[SqlValue]) -> Vec<Value> {
    params.iter().map(to_rusqlite).collect()
}

pub(crate) fn from_ref(value: ValueRef<'_>) -> io::Result<SqlValue> {
    match value {
        ValueRef::Null => Ok(SqlValue::Null),
        ValueRef::Integer(value) => Ok(SqlValue::Int(value)),
        ValueRef::Real(value) => Ok(SqlValue::Real(value)),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(|text| SqlValue::Text(text.to_string()))
            .map_err(|_| invalid("text value is not UTF-8")),
        ValueRef::Blob(bytes) => Ok(SqlValue::Blob(bytes.to_vec())),
    }
}

pub(crate) fn encode_key(value: &SqlValue) -> Vec<u8> {
    let mut out = Vec::new();
    match value {
        SqlValue::Null => out.push(0),
        SqlValue::Int(value) => {
            out.push(1);
            out.extend_from_slice(&value.to_le_bytes());
        }
        SqlValue::Real(value) => {
            out.push(2);
            out.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        SqlValue::Text(value) => {
            out.push(3);
            push_bytes(&mut out, value.as_bytes());
        }
        SqlValue::Blob(value) => {
            out.push(4);
            push_bytes(&mut out, value);
        }
    }
    out
}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}
