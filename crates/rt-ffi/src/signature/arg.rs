use super::ctype::CType;

/// A concrete argument value handed to [`Symbol::call`](crate::Symbol::call).
///
/// The variant must match the corresponding [`CType`] in the registered
/// signature; a mismatch is an [`Error`](crate::Error), never undefined
/// behaviour.
#[derive(Debug, Clone)]
pub enum Arg {
    /// An `i32` argument.
    I32(i32),
    /// An `i64` argument.
    I64(i64),
    /// A `str` argument. Copied into a `CString` for the duration of the call.
    Str(String),
    /// A `ptr` argument. Passed through verbatim; the callee may dereference it.
    Ptr(*mut std::ffi::c_void),
}

impl Arg {
    /// The [`CType`] this value marshals as.
    pub fn ctype(&self) -> CType {
        match self {
            Arg::I32(_) => CType::I32,
            Arg::I64(_) => CType::I64,
            Arg::Str(_) => CType::Str,
            Arg::Ptr(_) => CType::Ptr,
        }
    }

    /// An opaque-pointer argument.
    pub fn ptr(p: *mut std::ffi::c_void) -> Self {
        Arg::Ptr(p)
    }
}

impl From<i32> for Arg {
    fn from(v: i32) -> Self {
        Arg::I32(v)
    }
}

impl From<i64> for Arg {
    fn from(v: i64) -> Self {
        Arg::I64(v)
    }
}

impl From<String> for Arg {
    fn from(v: String) -> Self {
        Arg::Str(v)
    }
}

impl From<&str> for Arg {
    fn from(v: &str) -> Self {
        Arg::Str(v.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arg_ctype_matches_variant() {
        assert_eq!(Arg::from(1i32).ctype(), CType::I32);
        assert_eq!(Arg::from(1i64).ctype(), CType::I64);
        assert_eq!(Arg::from("x").ctype(), CType::Str);
        assert_eq!(Arg::ptr(std::ptr::null_mut()).ctype(), CType::Ptr);
    }
}
