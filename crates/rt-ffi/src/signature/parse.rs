use std::fmt;
use std::str::FromStr;

use crate::error::Error;

use super::ctype::CType;
use super::shape::Signature;

impl FromStr for Signature {
    type Err = Error;

    /// Parse the compact form `ret(arg, arg, ...)`.
    ///
    /// Whitespace around the return type, arguments and commas is ignored. An
    /// empty argument list is written `ret()`.
    ///
    /// ```
    /// use rt_ffi::Signature;
    ///
    /// let sig: Signature = "void(ptr, i32, str)".parse().unwrap();
    /// assert_eq!(sig.ret().as_str(), "void");
    /// assert_eq!(sig.arity(), 3);
    /// ```
    fn from_str(s: &str) -> Result<Self, Error> {
        let s = s.trim();
        let (ret, inner) = split(s)?;
        Signature::new(ret, parse_args(inner, s)?)
    }
}

impl fmt::Display for Signature {
    /// The compact form parsed by [`Signature::from_str`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.ret)?;
        write_args(f, &self.args)?;
        f.write_str(")")
    }
}

fn split(s: &str) -> Result<(CType, &str), Error> {
    let (open, close) = parens(s)?;
    let ret = CType::parse(&s[..open])?;
    Ok((ret, &s[open + 1..close]))
}

fn parens(s: &str) -> Result<(usize, usize), Error> {
    let open = s.find('(').ok_or_else(|| bad(s, "missing '('"))?;
    let close = s.rfind(')').ok_or_else(|| bad(s, "missing ')'"))?;
    if close < open {
        return Err(bad(s, "'(' must come before ')'"));
    }
    if !s[close + 1..].trim().is_empty() {
        return Err(bad(s, "trailing text after ')'"));
    }
    Ok((open, close))
}

fn parse_args(inner: &str, whole: &str) -> Result<Vec<CType>, Error> {
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    inner
        .split(',')
        .map(|part| parse_arg(part, whole))
        .collect()
}

fn parse_arg(part: &str, whole: &str) -> Result<CType, Error> {
    if part.trim().is_empty() {
        return Err(bad(whole, "empty argument type"));
    }
    CType::parse(part)
}

fn write_args(f: &mut fmt::Formatter<'_>, args: &[CType]) -> fmt::Result {
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        write!(f, "{arg}")?;
    }
    Ok(())
}

fn bad(signature: &str, reason: &'static str) -> Error {
    Error::BadSignature {
        signature: signature.trim().to_string(),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_displays_round_trip() {
        let cases = [
            "void()",
            "i32()",
            "i32(i32)",
            "i64(str)",
            "void(ptr, i32, str)",
        ];
        for case in cases {
            let sig: Signature = case.parse().unwrap();
            assert_eq!(sig.to_string(), case, "round-trip mismatch for {case}");
        }
    }

    #[test]
    fn parsing_tolerates_whitespace() {
        let sig: Signature = " i64 ( str , i32 ) ".parse().unwrap();
        assert_eq!(sig.ret(), CType::I64);
        assert_eq!(sig.args(), &[CType::Str, CType::I32]);
    }

    #[test]
    fn rejects_malformed_strings() {
        for malformed in [
            "",
            "i32",
            "i32(",
            "i32)",
            "i32(nope)",
            "i32(i32",
            "(i32)",
            "i32()extra",
        ] {
            assert!(
                malformed.parse::<Signature>().is_err(),
                "expected {malformed:?} to fail"
            );
        }
    }
}
