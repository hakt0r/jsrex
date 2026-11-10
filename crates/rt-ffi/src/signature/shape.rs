use crate::error::Error;

use super::ctype::{CType, MAX_ARGS};

/// A foreign function's shape: a return type and a list of argument types.
///
/// Register it with [`Library::resolve`](crate::Library::resolve); the resulting
/// [`Symbol`](crate::Symbol) then checks arguments against it on every call.
///
/// ```
/// use rt_ffi::{CType, Signature};
///
/// // size_t strlen(const char *);
/// let sig = Signature::new(CType::I64, [CType::Str]).unwrap();
/// assert_eq!(sig.to_string(), "i64(str)");
/// assert_eq!(sig.arity(), 1);
/// assert_eq!(sig.ret(), CType::I64);
///
/// // Round-trips through its compact string form.
/// assert_eq!("i64(str)".parse::<Signature>().unwrap(), sig);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Signature {
    pub(super) ret: CType,
    pub(super) args: Vec<CType>,
}

impl Signature {
    /// Build a signature, validating the return and each argument position.
    ///
    /// Fails if `ret` is [`CType::Str`], if any argument is [`CType::Void`], or
    /// if there are more than [`MAX_ARGS`] arguments.
    pub fn new(ret: CType, args: impl IntoIterator<Item = CType>) -> Result<Self, Error> {
        let sig = Signature {
            ret,
            args: args.into_iter().collect(),
        };
        sig.validate()?;
        Ok(sig)
    }

    fn validate(&self) -> Result<(), Error> {
        self.validate_ret()?;
        self.validate_args()?;
        self.validate_arity()
    }

    fn validate_ret(&self) -> Result<(), Error> {
        if self.ret.valid_ret() {
            return Ok(());
        }
        Err(self.bad("a `str` return is unsupported: the string length is unknown"))
    }

    fn validate_args(&self) -> Result<(), Error> {
        if self.args.iter().all(|arg| arg.valid_arg()) {
            return Ok(());
        }
        Err(self.bad("`void` is not a valid argument type"))
    }

    fn validate_arity(&self) -> Result<(), Error> {
        if self.args.len() <= MAX_ARGS {
            return Ok(());
        }
        Err(Error::TooManyArgs {
            max: MAX_ARGS,
            got: self.args.len(),
        })
    }

    fn bad(&self, reason: &'static str) -> Error {
        Error::BadSignature {
            signature: self.to_string(),
            reason,
        }
    }

    /// The return type.
    pub fn ret(&self) -> CType {
        self.ret
    }

    /// The argument types, in order.
    pub fn args(&self) -> &[CType] {
        &self.args
    }

    /// How many arguments the function takes.
    pub fn arity(&self) -> usize {
        self.args.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_str_return() {
        let err = Signature::new(CType::Str, []).unwrap_err();
        assert!(matches!(err, Error::BadSignature { .. }), "{err}");
        assert!("str()".parse::<Signature>().is_err());
        assert!("str(i32)".parse::<Signature>().is_err());
    }

    #[test]
    fn rejects_void_argument() {
        assert!(Signature::new(CType::Void, [CType::Void]).is_err());
        assert!("void(void)".parse::<Signature>().is_err());
    }

    #[test]
    fn enforces_max_arity() {
        let many = vec![CType::I64; MAX_ARGS];
        assert!(Signature::new(CType::I64, many.clone()).is_ok());

        let too_many = vec![CType::I64; MAX_ARGS + 1];
        assert!(matches!(
            Signature::new(CType::I64, too_many),
            Err(Error::TooManyArgs { .. })
        ));
    }
}
