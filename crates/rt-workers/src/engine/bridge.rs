//! The op↔message bridge: JSON values crossing the op boundary and the op error
//! helpers.
//!
//! The worker boundary is type-erased ([`crate::Message`] is `Box<dyn Any>`), but
//! the JS boundary is not. Messages therefore cross as
//! [`serde_json::Value`](deno_core::serde_json::Value), boxed on the way in and
//! downcast back to a `Value` on the way out (an opaque body reads back as
//! `null`, never a leak of the Rust type).

use std::io;

use deno_core::serde_json::Value;

use crate::{Message, PostError, WorkerError, WorkerStartupError};

/// A JS value crossing the op boundary.
///
/// `deno_ops` rejects `serde_json::Value` as an op argument (it is ambiguous with
/// `v8::Value`), so the bridge uses this plain serde newtype; it round-trips as an
/// ordinary JSON value without the ambiguity.
#[derive(Clone, Debug, deno_core::serde::Serialize, deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub struct JsValue(pub Value);

/// Box a JS value as a type-erased [`Message`].
pub(crate) fn message_from_value(value: JsValue) -> Message {
    Box::new(value.0)
}

/// Recover a JS value from a [`Message`]. Opaque bodies (anything that is not a
/// `serde_json::Value`) read back as `null`.
pub(crate) fn value_from_message(message: Message) -> JsValue {
    let value = match message.downcast::<Value>() {
        Ok(value) => *value,
        Err(other) => {
            if let Some(text) = other.downcast_ref::<String>() {
                Value::String(text.clone())
            } else if let Some(text) = other.downcast_ref::<&'static str>() {
                Value::String((*text).to_string())
            } else if let Some(error) = other.downcast_ref::<WorkerStartupError>() {
                startup_value(&error.message)
            } else {
                Value::Null
            }
        }
    };
    JsValue(value)
}

/// The JS shape of a startup failure: `{ __jsrexStartupError: "…" }`, which
/// the app table treats as a failed readiness handshake.
fn startup_value(message: &str) -> Value {
    let mut object = deno_core::serde_json::Map::new();
    object.insert(
        "__jsrexStartupError".to_string(),
        Value::String(message.to_string()),
    );
    Value::Object(object)
}

/// Wrap an arbitrary failure as an op error under the `rt:workers:` prefix.
pub(crate) fn worker_error(message: impl std::fmt::Display) -> io::Error {
    io::Error::other(message.to_string())
}

/// The error for reaching `parentPort` outside a worker runtime.
pub(crate) fn not_a_worker() -> io::Error {
    io::Error::other("rt:workers: parentPort is only available inside a worker")
}

/// Wrap a [`PostError`] as an op error under the `rt:workers:` prefix.
pub(crate) fn post_error(error: PostError) -> io::Error {
    io::Error::other(format!("rt:workers: {error}"))
}

/// Wrap a [`WorkerError`] as an op error under the `rt:workers:` prefix.
pub(crate) fn join_error(error: WorkerError) -> io::Error {
    io::Error::other(format!("rt:workers: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_through_json() {
        let value = Value::from(42);
        let message = message_from_value(JsValue(value.clone()));
        assert_eq!(value_from_message(message).0, value);
    }

    #[test]
    fn opaque_messages_read_back_as_null() {
        let message: Message = Box::new(7u32);
        assert_eq!(value_from_message(message).0, Value::Null);
    }

    #[test]
    fn strings_survive_as_strings() {
        let message: Message = Box::new(String::from("hello"));
        assert_eq!(value_from_message(message).0, Value::from("hello"));
    }
}
