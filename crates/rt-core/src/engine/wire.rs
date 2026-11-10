/// `stat` a path for a file body's `content-length` and a content-type guess.
pub(crate) fn file_info(path: &str) -> (u64, Option<&'static str>) {
    let ct = {
        let ext = path.rsplit('.').next().unwrap_or("");
        match ext {
            "html" | "htm" => Some("text/html; charset=utf-8"),
            "txt" | "log" => Some("text/plain; charset=utf-8"),
            "json" | "map" => Some("application/json; charset=utf-8"),
            "css" => Some("text/css; charset=utf-8"),
            "js" | "mjs" => Some("text/javascript; charset=utf-8"),
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "gif" => Some("image/gif"),
            "webp" => Some("image/webp"),
            "ico" => Some("image/x-icon"),
            "svg" => Some("image/svg+xml"),
            "woff2" => Some("font/woff2"),
            "wasm" => Some("application/wasm"),
            _ => None,
        }
    };
    let size = std::ffi::CString::new(path)
        .ok()
        .and_then(|c| {
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::stat(c.as_ptr(), &mut st) } == 0 {
                Some(st.st_size.max(0) as u64)
            } else {
                None
            }
        })
        .unwrap_or(0);
    (size, ct)
}

/// Iterate `(name, value)` pairs from a packed `name\0value\0name\0value\0…`
/// blob (the compact header form the JS `<Headers>` glue produces/consumes).
pub(crate) fn header_blob(blob: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = blob;
    std::iter::from_fn(move || {
        let name_end = rest.find('\0')?;
        let name = &rest[..name_end];
        let after = &rest[name_end + 1..];
        let value_end = after.find('\0')?;
        let value = &after[..value_end];
        rest = &after[value_end + 1..];
        Some((name, value))
    })
}

#[inline]
pub(crate) fn le_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[inline]
pub(crate) fn put_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

#[inline]
pub(crate) fn put(out: &mut [u8], pos: &mut usize, bytes: &[u8]) {
    out[*pos..*pos + bytes.len()].copy_from_slice(bytes);
    *pos += bytes.len();
}

#[inline]
pub(crate) fn put_uint(out: &mut [u8], pos: &mut usize, mut n: u64) {
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    put(out, pos, &tmp[i..]);
}

/// Case-insensitive: does the raw request/response head carry header `name`?
pub(crate) fn head_has(head: &[u8], name: &[u8]) -> bool {
    let mut i = 0;
    while i < head.len() && head[i] != b'\n' {
        i += 1;
    }
    if i < head.len() {
        i += 1;
    }
    while i < head.len() {
        if head[i] == b'\r' || head[i] == b'\n' {
            break;
        }
        let start = i;
        let mut j = i;
        while j < head.len() && head[j] != b':' {
            j += 1;
        }
        if j >= head.len() {
            break;
        }
        if head[start..j].eq_ignore_ascii_case(name) {
            return true;
        }
        while i < head.len() && head[i] != b'\n' {
            i += 1;
        }
        if i < head.len() {
            i += 1;
        }
    }
    false
}

/// Bytes that serialize to a JS `Uint8Array` (not an array of numbers), which is
/// what the JS surfaces (`rt:io`, `rt:net`) decode.
pub(crate) struct Bytes(pub(crate) Vec<u8>);

impl deno_core::serde::Serialize for Bytes {
    fn serialize<S: deno_core::serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

/// Bytes arriving from JS as a `Uint8Array` (or a byte array / string / `null`).
///
/// `serde_v8` maps a typed array to `visit_byte_buf` only under `deserialize_any`,
/// which a `serde_json::Value` cannot accept (it rejects the byte-array type), so
/// request/response bodies use this purpose-built type instead.
pub(crate) struct BodyBytes(pub(crate) Vec<u8>);

impl<'de> deno_core::serde::Deserialize<'de> for BodyBytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: deno_core::serde::Deserializer<'de>,
    {
        struct BodyVisitor;

        impl<'de> deno_core::serde::de::Visitor<'de> for BodyVisitor {
            type Value = BodyBytes;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a byte array, string, or null")
            }

            fn visit_unit<E: deno_core::serde::de::Error>(self) -> Result<BodyBytes, E> {
                Ok(BodyBytes(Vec::new()))
            }

            fn visit_bytes<E: deno_core::serde::de::Error>(self, v: &[u8]) -> Result<BodyBytes, E> {
                Ok(BodyBytes(v.to_vec()))
            }

            fn visit_byte_buf<E: deno_core::serde::de::Error>(
                self,
                v: Vec<u8>,
            ) -> Result<BodyBytes, E> {
                Ok(BodyBytes(v))
            }

            fn visit_str<E: deno_core::serde::de::Error>(self, v: &str) -> Result<BodyBytes, E> {
                Ok(BodyBytes(v.as_bytes().to_vec()))
            }

            fn visit_seq<A: deno_core::serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<BodyBytes, A::Error> {
                let mut out = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    out.push(byte);
                }
                Ok(BodyBytes(out))
            }
        }

        deserializer.deserialize_any(BodyVisitor)
    }
}
