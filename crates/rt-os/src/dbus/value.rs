//! Demarshalling a D-Bus body into [`Value`]s.
//!
//! Only the types systemd and logind return are decoded: basic values,
//! variants, arrays and structs. A signature is consumed left to right, and an
//! array remembers the element type so its (byte-counted) body can be decoded
//! until the budget runs out. Alignment is the wire contract: `y/g/v` are 1,
//! `n/q` 2, `b/u/i/s/o/a` 4, `x/t/d/(/{` 8.

use std::io;

use super::malformed;
use super::reader::Reader;

/// One decoded D-Bus value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `y`
    Byte(u8),
    /// `b`
    Bool(bool),
    /// `u`
    U32(u32),
    /// `i`
    I32(i32),
    /// `x`
    I64(i64),
    /// `t`
    U64(u64),
    /// `s`
    Str(String),
    /// `o`
    Path(String),
    /// `g`
    Signature(String),
    /// `a…`
    Array(Vec<Value>),
    /// `a{…}`
    Dict(Vec<(Value, Value)>),
    /// `(…)`
    Struct(Vec<Value>),
    /// `v`
    Variant(Box<Value>),
}

impl Value {
    /// The value as a string, when it is one (`s`, `o`, or a variant holding one).
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(text) | Value::Path(text) => Some(text),
            Value::Variant(inner) => inner.as_str(),
            _ => None,
        }
    }

    /// The value as a `u32`, when it is one (or a variant holding one).
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::U32(value) => Some(*value),
            Value::Variant(inner) => inner.as_u32(),
            _ => None,
        }
    }

    /// The value as a boolean, when it is one (or a variant holding one).
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            Value::Variant(inner) => inner.as_bool(),
            _ => None,
        }
    }
}

/// Decode every value a body signature names.
pub fn decode(signature: &str, body: &[u8]) -> io::Result<Vec<Value>> {
    let mut sig = Sig::new(signature);
    let mut reader = Reader::new(body);
    let mut values = Vec::new();
    while !sig.done() {
        values.push(decode_one(&mut sig, &mut reader)?);
    }
    Ok(values)
}

#[derive(Clone, Copy)]
struct Sig<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Sig<'a> {
    fn new(text: &'a str) -> Self {
        Sig {
            text: text.as_bytes(),
            at: 0,
        }
    }

    fn done(&self) -> bool {
        self.at >= self.text.len()
    }

    fn peek(&self) -> io::Result<u8> {
        self.text.get(self.at).copied().ok_or_else(malformed)
    }

    fn next(&mut self) -> io::Result<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Ok(byte)
    }

    fn expect(&mut self, wanted: u8) -> io::Result<()> {
        match self.next()? {
            byte if byte == wanted => Ok(()),
            _ => Err(malformed()),
        }
    }
}

fn alignment(code: u8) -> io::Result<usize> {
    match code {
        b'y' | b'g' | b'v' => Ok(1),
        b'n' | b'q' => Ok(2),
        b'b' | b'u' | b'i' | b's' | b'o' | b'a' | b'h' => Ok(4),
        b'x' | b't' | b'd' | b'(' | b'{' => Ok(8),
        _ => Err(malformed()),
    }
}

fn decode_one(sig: &mut Sig, reader: &mut Reader) -> io::Result<Value> {
    match sig.next()? {
        b'y' => Ok(Value::Byte(reader.u8()?)),
        b'b' => Ok(Value::Bool(reader.u32()? != 0)),
        b'u' | b'h' => Ok(Value::U32(reader.u32()?)),
        b'i' => Ok(Value::I32(reader.u32()? as i32)),
        b'x' => Ok(Value::I64(reader.u64()? as i64)),
        b't' => Ok(Value::U64(reader.u64()?)),
        b's' => Ok(Value::Str(reader.string()?)),
        b'o' => Ok(Value::Path(reader.string()?)),
        b'g' => Ok(Value::Signature(reader.signature()?)),
        b'v' => {
            let inner = reader.signature()?;
            let mut inner_sig = Sig::new(&inner);
            Ok(Value::Variant(Box::new(decode_one(
                &mut inner_sig,
                reader,
            )?)))
        }
        b'a' => decode_array(sig, reader),
        b'(' => {
            reader.align(8)?;
            let mut fields = Vec::new();
            while sig.peek()? != b')' {
                fields.push(decode_one(sig, reader)?);
            }
            sig.expect(b')')?;
            Ok(Value::Struct(fields))
        }
        _ => Err(malformed()),
    }
}

fn decode_array(sig: &mut Sig, reader: &mut Reader) -> io::Result<Value> {
    let element = *sig;
    let dict = sig.peek()? == b'{';
    let element_alignment = if dict { 8 } else { alignment(sig.peek()?)? };
    skip_type(sig)?;
    reader.align(4)?;
    let length = reader.u32()? as usize;
    reader.align(element_alignment)?;
    let start = reader.position();
    if dict {
        let mut pairs = Vec::new();
        while reader.position() - start < length {
            let mut entry = element;
            entry.expect(b'{')?;
            reader.align(8)?;
            let key = decode_one(&mut entry, reader)?;
            let value = decode_one(&mut entry, reader)?;
            entry.expect(b'}')?;
            pairs.push((key, value));
        }
        Ok(Value::Dict(pairs))
    } else {
        let mut items = Vec::new();
        while reader.position() - start < length {
            let mut item = element;
            items.push(decode_one(&mut item, reader)?);
        }
        Ok(Value::Array(items))
    }
}

fn skip_type(sig: &mut Sig) -> io::Result<()> {
    match sig.next()? {
        b'a' => skip_type(sig),
        b'(' => {
            while sig.peek()? != b')' {
                skip_type(sig)?;
            }
            sig.expect(b')')
        }
        b'{' => {
            skip_type(sig)?;
            skip_type(sig)?;
            sig.expect(b'}')
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u32(body: &mut Vec<u8>, value: u32) {
        while body.len() % 4 != 0 {
            body.push(0);
        }
        body.extend(value.to_le_bytes());
    }

    fn push_string(body: &mut Vec<u8>, text: &str) {
        while body.len() % 4 != 0 {
            body.push(0);
        }
        body.extend((text.len() as u32).to_le_bytes());
        body.extend(text.as_bytes());
        body.push(0);
    }

    fn finish_array(body: &mut Vec<u8>, start: usize) {
        let length = (body.len() - start) as u32;
        body[..4].copy_from_slice(&length.to_le_bytes());
    }

    #[test]
    fn a_variant_unwraps_to_its_value() {
        let mut body = vec![1, b's', 0];
        push_string(&mut body, "ok");
        let values = decode("v", &body).expect("variant");
        assert_eq!(values[0].as_str(), Some("ok"));
    }

    #[test]
    fn a_string_array_decodes_each_element() {
        let mut body = vec![0, 0, 0, 0];
        let start = body.len();
        push_string(&mut body, "a");
        push_string(&mut body, "bc");
        finish_array(&mut body, start);
        let values = decode("as", &body).expect("array");
        assert_eq!(
            values,
            [Value::Array(vec![
                Value::Str("a".into()),
                Value::Str("bc".into())
            ])]
        );
    }

    #[test]
    fn a_struct_array_decodes_list_jobs() {
        // One (u s s s o o) entry: the shape of org.freedesktop.systemd1 ListJobs.
        let mut body = vec![0, 0, 0, 0];
        while body.len() % 8 != 0 {
            body.push(0);
        }
        let start = body.len();
        push_u32(&mut body, 7);
        for text in [
            "cups.service",
            "start",
            "running",
            "/org/freedesktop/systemd1/job/7",
            "/org/freedesktop/systemd1/unit/cups_2eservice",
        ] {
            push_string(&mut body, text);
        }
        finish_array(&mut body, start);
        let values = decode("a(usssoo)", &body).expect("jobs");
        let Value::Array(items) = &values[0] else {
            panic!("expected an array");
        };
        let Value::Struct(fields) = &items[0] else {
            panic!("expected a struct");
        };
        assert_eq!(fields[0].as_u32(), Some(7));
        assert_eq!(fields[1].as_str(), Some("cups.service"));
        assert_eq!(fields[3].as_str(), Some("running"));
        assert_eq!(
            fields[5].as_str(),
            Some("/org/freedesktop/systemd1/unit/cups_2eservice")
        );
    }

    #[test]
    fn a_string_dict_decodes_pairs() {
        let mut body = vec![0, 0, 0, 0];
        while body.len() % 8 != 0 {
            body.push(0);
        }
        let start = body.len();
        push_string(&mut body, "k");
        body.push(1);
        body.push(b's');
        body.push(0);
        push_string(&mut body, "v");
        finish_array(&mut body, start);
        let values = decode("a{sv}", &body).expect("dict");
        let Value::Dict(pairs) = &values[0] else {
            panic!("expected a dict");
        };
        assert_eq!(pairs[0].0.as_str(), Some("k"));
        assert_eq!(pairs[0].1.as_str(), Some("v"));
    }

    #[test]
    fn a_truncated_body_is_an_error() {
        let body = [3, 0, 0, 0, b'a'];
        assert!(decode("s", &body).is_err());
    }
}
