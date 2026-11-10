//! The marshalable type subset, and the [`Signature`] that describes a foreign
//! function before it is called.
//!
//! A signature is registered with [`Library::resolve`](crate::Library::resolve)
//! *before* the symbol is ever called. The call then validates every argument
//! against that signature, so a mis-typed argument is a clear [`Error`](crate::Error) rather
//! than undefined behaviour.
//!
//! # The supported subset
//!
//! | Type  | C spelling            | As an argument            | As a return      |
//! |-------|-----------------------|---------------------------|------------------|
//! | `i32` | `int`, `pid_t`        | 32-bit integer            | 32-bit integer   |
//! | `i64` | `long`, `size_t`      | 64-bit integer            | 64-bit integer   |
//! | `str` | `const char *`        | NUL-terminated string     | *not allowed*    |
//! | `ptr` | `void *`              | opaque pointer            | opaque pointer   |
//! | `void`| `void`                | *not allowed*             | no value         |
//!
//! Everything outside this table — floats, structs passed or returned by value,
//! variadic functions, 128-bit integers — is deliberately unsupported. See the
//! crate-level docs for the ABI contract this restriction buys us.

mod arg;
mod ctype;
mod parse;
mod ret;
mod shape;

pub use arg::Arg;
pub use ctype::{CType, MAX_ARGS};
pub use ret::Ret;
pub use shape::Signature;
