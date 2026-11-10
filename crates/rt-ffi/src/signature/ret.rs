use super::ctype::CType;

/// The value a call produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ret {
    /// An `i32` return.
    I32(i32),
    /// An `i64` return.
    I64(i64),
    /// A `ptr` return. Raw here; the ops layer interns it as an opaque handle so
    /// JS never sees a pointer (see [`crate::Ffi::invoke`]).
    Ptr(*mut std::ffi::c_void),
    /// A `void` return.
    Void,
}

impl Ret {
    /// The [`CType`] this value corresponds to.
    pub fn ctype(&self) -> CType {
        match self {
            Ret::I32(_) => CType::I32,
            Ret::I64(_) => CType::I64,
            Ret::Ptr(_) => CType::Ptr,
            Ret::Void => CType::Void,
        }
    }

    /// The value as an `i32`, if it is one.
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Ret::I32(v) => Some(*v),
            _ => None,
        }
    }

    /// The value as an `i64`, if it is one.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Ret::I64(v) => Some(*v),
            _ => None,
        }
    }

    /// The value as a raw pointer, if it is one.
    pub fn as_ptr(&self) -> Option<*mut std::ffi::c_void> {
        match self {
            Ret::Ptr(p) => Some(*p),
            _ => None,
        }
    }
}
