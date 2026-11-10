//! D-Bus wire marshalling, limited to the types `rt:desktop` emits.
//!
//! The alignment numbers here are the wire contract (the D-Bus specification's
//! type alignments), not arbitrary padding: an array's length excludes the
//! padding between it and its first element, and structs are 8-aligned.

/// A method call: the addressed endpoint plus its argument list.
pub struct Call<'a> {
    pub destination: &'a str,
    pub path: &'a str,
    pub interface: &'a str,
    pub member: &'a str,
    pub args: &'a [Arg<'a>],
}

/// A marshallable argument. Only the types the desktop portals and the
/// systemd/logind calls use.
pub enum Arg<'a> {
    Str(&'a str),
    Bool(bool),
    U32(u32),
    I32(i32),
    StrArray(&'a [&'a str]),
    Dict(&'a [(&'a str, Arg<'a>)]),
}

const METHOD_CALL: u8 = 1;
const LITTLE_ENDIAN: u8 = b'l';

/// Marshal a method call with `serial`, in little-endian wire order.
pub fn method_call(serial: u32, call: &Call) -> Vec<u8> {
    let body = body_of(call.args);
    let mut out = Vec::with_capacity(160 + body.len());
    out.extend([LITTLE_ENDIAN, METHOD_CALL, 0, 1]);
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(serial.to_le_bytes());
    write_fields(&mut out, call);
    align(&mut out, 8);
    out.extend_from_slice(&body);
    out
}

fn body_of(args: &[Arg]) -> Vec<u8> {
    let mut out = Vec::new();
    for arg in args {
        arg.write(&mut out);
    }
    out
}

impl Arg<'_> {
    fn kind(&self) -> &'static str {
        match self {
            Arg::Str(_) => "s",
            Arg::Bool(_) => "b",
            Arg::U32(_) => "u",
            Arg::I32(_) => "i",
            Arg::StrArray(_) => "as",
            Arg::Dict(_) => "a{sv}",
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Arg::Str(value) => write_string(out, value),
            Arg::Bool(value) => write_u32(out, u32::from(*value)),
            Arg::U32(value) => write_u32(out, *value),
            Arg::I32(value) => write_u32(out, *value as u32),
            Arg::StrArray(items) => write_str_array(out, items),
            Arg::Dict(entries) => write_dict(out, entries),
        }
    }
}

fn write_fields(out: &mut Vec<u8>, call: &Call) {
    align(out, 4);
    let length_at = out.len();
    out.extend(0u32.to_le_bytes());
    align(out, 8);
    let start = out.len();
    write_field(out, 1, "o", call.path);
    write_field(out, 2, "s", call.interface);
    write_field(out, 3, "s", call.member);
    write_field(out, 6, "s", call.destination);
    let signature = signature_of(call.args);
    if !signature.is_empty() {
        write_field(out, 8, "g", &signature);
    }
    patch_length(out, length_at, start);
}

fn write_field(out: &mut Vec<u8>, code: u8, kind: &str, value: &str) {
    align(out, 8);
    out.push(code);
    write_signature(out, kind);
    if kind == "g" {
        write_signature(out, value);
    } else {
        write_string(out, value);
    }
}

fn signature_of(args: &[Arg]) -> String {
    let mut out = String::new();
    for arg in args {
        out.push_str(arg.kind());
    }
    out
}

fn write_str_array(out: &mut Vec<u8>, items: &[&str]) {
    align(out, 4);
    let length_at = out.len();
    out.extend(0u32.to_le_bytes());
    let start = out.len();
    for item in items {
        write_string(out, item);
    }
    patch_length(out, length_at, start);
}

fn write_dict<'a>(out: &mut Vec<u8>, entries: &[(&'a str, Arg<'a>)]) {
    align(out, 4);
    let length_at = out.len();
    out.extend(0u32.to_le_bytes());
    align(out, 8);
    let start = out.len();
    for (key, value) in entries {
        align(out, 8);
        write_string(out, key);
        write_signature(out, value.kind());
        value.write(out);
    }
    patch_length(out, length_at, start);
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    align(out, 4);
    out.extend(value.to_le_bytes());
}

fn write_string(out: &mut Vec<u8>, value: &str) {
    align(out, 4);
    out.extend((value.len() as u32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
    out.push(0);
}

fn write_signature(out: &mut Vec<u8>, value: &str) {
    out.push(value.len() as u8);
    out.extend_from_slice(value.as_bytes());
    out.push(0);
}

fn align(out: &mut Vec<u8>, to: usize) {
    out.resize(align_up(out.len(), to), 0);
}

fn align_up(position: usize, to: usize) -> usize {
    position.div_ceil(to) * to
}

fn patch_length(out: &mut [u8], at: usize, start: usize) {
    let length = (out.len() - start) as u32;
    out[at..at + 4].copy_from_slice(&length.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marshal(args: &[Arg]) -> Vec<u8> {
        body_of(args)
    }

    #[test]
    fn a_signature_string_is_derived_from_the_arguments() {
        let args = [Arg::Str(""), Arg::Str("https://x"), Arg::Dict(&[])];
        assert_eq!(signature_of(&args), "ssa{sv}");
    }

    #[test]
    fn the_notify_signature_matches_the_freedesktop_spec() {
        let args = [
            Arg::Str("jsrex"),
            Arg::U32(0),
            Arg::Str(""),
            Arg::Str("t"),
            Arg::Str("b"),
            Arg::StrArray(&[]),
            Arg::Dict(&[]),
            Arg::I32(-1),
        ];
        assert_eq!(signature_of(&args), "susssasa{sv}i");
    }

    #[test]
    fn a_boolean_is_a_four_byte_uint32() {
        let args = [Arg::Bool(true), Arg::Bool(false)];
        assert_eq!(signature_of(&args), "bb");
        assert_eq!(marshal(&args), [1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn strings_are_length_prefixed_and_nul_terminated() {
        assert_eq!(marshal(&[Arg::Str("hi")]), [2, 0, 0, 0, b'h', b'i', 0]);
    }

    #[test]
    fn an_empty_dict_is_a_zero_length_array_with_element_padding() {
        let bytes = marshal(&[Arg::Dict(&[])]);
        assert_eq!(bytes, [0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_string_dict_has_a_padded_length_and_entries() {
        let entries = [("title", Arg::Str("x"))];
        let bytes = marshal(&[Arg::Dict(&entries)]);
        let length = u32::from_le_bytes(bytes[..4].try_into().expect("length"));
        assert_eq!(
            length as usize,
            bytes.len() - 8,
            "length excludes field and padding"
        );
        assert_eq!(bytes[4..8], [0, 0, 0, 0], "entry is 8-aligned");
        assert_eq!(&bytes[12..18], b"title\0");
        assert_eq!(&bytes[18..21], [1, b's', 0], "value is a string variant");
    }

    #[test]
    fn alignment_pads_to_the_boundary() {
        let mut out = vec![1, 2, 3];
        align(&mut out, 4);
        assert_eq!(out, [1, 2, 3, 0]);
    }
}
