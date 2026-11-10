use std::fmt;

use crate::error::Error;

/// The largest number of arguments a call may pass.
///
/// This bounds the dispatch table in [`crate::library`]. Twelve is far beyond
/// what any C function in the supported subset wants; it exists so the marshaller
/// can index a fixed-size array instead of allocating.
pub const MAX_ARGS: usize = 12;

/// A single C type in the supported subset.
///
/// One enum serves both argument and return positions; [`CType::valid_arg`] and
/// [`CType::valid_ret`] say which values may appear where, and
/// [`Signature::new`](crate::Signature::new) enforces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CType {
    /// A 32-bit integer (`int`, `pid_t`, `unsigned int`).
    I32,
    /// A 64-bit integer (`long`, `size_t`, `int64_t`, `unsigned long`).
    I64,
    /// A NUL-terminated C string, passed as `*const c_char`. Valid as an argument
    /// only — the callee's return length is unknowable, so a `str` return is
    /// rejected at registration.
    Str,
    /// An opaque pointer, passed and returned as `void *`. The runtime never
    /// dereferences it.
    Ptr,
    /// No value (`void`). Valid as a return only.
    Void,
}

impl CType {
    /// The lower-case spelling used in signature strings.
    pub const fn as_str(self) -> &'static str {
        match self {
            CType::I32 => "i32",
            CType::I64 => "i64",
            CType::Str => "str",
            CType::Ptr => "ptr",
            CType::Void => "void",
        }
    }

    /// Parse a single type spelling.
    pub fn parse(s: &str) -> Result<Self, Error> {
        match s.trim() {
            "i32" => Ok(CType::I32),
            "i64" => Ok(CType::I64),
            "str" => Ok(CType::Str),
            "ptr" => Ok(CType::Ptr),
            "void" => Ok(CType::Void),
            other => Err(Error::BadSignature {
                signature: other.to_string(),
                reason: "unknown type (expected one of i32, i64, str, ptr, void)",
            }),
        }
    }

    /// Whether this type may appear in an argument list.
    pub const fn valid_arg(self) -> bool {
        !matches!(self, CType::Void)
    }

    /// Whether this type may appear in return position.
    pub const fn valid_ret(self) -> bool {
        !matches!(self, CType::Str)
    }

    /// Whether the callee is declared to return nothing.
    pub const fn is_void(self) -> bool {
        matches!(self, CType::Void)
    }
}

impl fmt::Display for CType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
