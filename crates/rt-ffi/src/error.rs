//! Errors from loading, resolving and calling foreign symbols.
//!
//! Every failure mode in this crate is reported as an [`Error`] value. Nothing
//! in the load/resolve path panics on bad input: an unloadable path, an unknown
//! symbol, a malformed signature or a mis-marshalled argument are all ordinary
//! `Err`s. The only panics in the crate are deliberate `unreachable!`s on
//! invariants the type system cannot express.

use std::fmt;

use crate::signature::CType;

/// Everything that can go wrong loading a [`Library`](crate::Library),
/// resolving a [`Symbol`](crate::Symbol), or calling one.
///
/// Variants are grouped by phase so a caller (in practice, an `op_ffi_*` op)
/// can map them to a clear JS `Error` message. `Display` is written to be that
/// message: it names the path or symbol involved.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// `dlopen` failed for `path`. Produced by [`Library::open`](crate::Library::open).
    Open {
        /// The path or soname that was requested.
        path: String,
        /// The underlying `dlopen` error.
        source: libloading::Error,
    },

    /// Obtaining a handle to the running program's own symbols failed.
    This {
        /// The underlying `dlopen` error.
        source: libloading::Error,
    },

    /// `dlsym` failed for `name`. Produced by
    /// [`Library::resolve`](crate::Library::resolve).
    Symbol {
        /// The symbol that was requested.
        name: String,
        /// The underlying `dlsym` error.
        source: libloading::Error,
    },

    /// A signature string did not parse, or a type was used in a position it
    /// cannot occupy (`str` as a return, `void` as an argument).
    BadSignature {
        /// The offending signature, as written.
        signature: String,
        /// Why it was rejected.
        reason: &'static str,
    },

    /// A [`LibId`](crate::LibId) that was never handed out, or one already closed.
    UnknownLibrary(u32),

    /// A [`SymId`](crate::SymId) that was never handed out, or one already closed.
    UnknownSymbol(u32),

    /// An opaque pointer handle that was never handed out.
    UnknownHandle(u64),

    /// Memory access through the null handle. `0` names NULL, which is readable
    /// as an address but never a valid payload for `read_memory`/`write_memory`.
    NullPointer,

    /// The call supplied a different number of arguments than the registered
    /// signature declares.
    Arity {
        /// The registered signature.
        signature: String,
        /// How many arguments it declares.
        expected: usize,
        /// How many were supplied.
        got: usize,
    },

    /// The argument at `index` has a different type than the signature declares.
    ArgType {
        /// Position of the offending argument.
        index: usize,
        /// The type the signature declared.
        expected: CType,
        /// The type that was actually supplied.
        got: CType,
    },

    /// A `str` argument contained an interior NUL byte and cannot be a C string.
    InteriorNul {
        /// Position of the offending argument.
        index: usize,
    },

    /// More arguments were supplied than [`MAX_ARGS`](crate::MAX_ARGS) supports.
    TooManyArgs {
        /// The maximum supported arity.
        max: usize,
        /// How many were supplied.
        got: usize,
    },

    /// Unloading the library failed.
    Close {
        /// The underlying `dlclose` error.
        source: libloading::Error,
    },

    /// The handle space for `what` (a library, symbol or pointer id) is full.
    /// Ids are never reused, so this is a hard stop rather than a silent wrap.
    Exhausted {
        /// Which handle space ran out.
        what: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Open { path, source } => {
                write!(f, "cannot open shared object {path:?}: {source}")
            }
            Error::This { source } => {
                write!(f, "cannot open the running program's symbols: {source}")
            }
            Error::Symbol { name, source } => {
                write!(f, "cannot resolve symbol {name:?}: {source}")
            }
            Error::BadSignature { signature, reason } => {
                write!(f, "invalid FFI signature {signature:?}: {reason}")
            }
            Error::UnknownLibrary(id) => write!(f, "unknown or closed library handle {id}"),
            Error::UnknownSymbol(id) => write!(f, "unknown or closed symbol handle {id}"),
            Error::UnknownHandle(id) => write!(f, "unknown pointer handle {id}"),
            Error::NullPointer => write!(f, "null pointer handle"),
            Error::Arity {
                signature,
                expected,
                got,
            } => write!(
                f,
                "argument count mismatch for {signature}: expected {expected}, got {got}"
            ),
            Error::ArgType {
                index,
                expected,
                got,
            } => write!(f, "argument {index} has type {got}, expected {expected}"),
            Error::InteriorNul { index } => {
                write!(f, "argument {index} is a string with an interior NUL byte")
            }
            Error::TooManyArgs { max, got } => {
                write!(
                    f,
                    "too many arguments: {got} supplied, the maximum is {max}"
                )
            }
            Error::Close { source } => write!(f, "cannot unload shared object: {source}"),
            Error::Exhausted { what } => write!(f, "{what} handle space exhausted"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Open { source, .. }
            | Error::This { source }
            | Error::Symbol { source, .. }
            | Error::Close { source } => Some(source),
            _ => None,
        }
    }
}
