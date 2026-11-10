//! Argument and result views over the plugin ABI's tagged values.

use std::cell::RefCell;

use super::{
    Arg, Bytes, Out, KIND_BOOL, KIND_BYTES, KIND_ERROR, KIND_F64, KIND_JSON, KIND_STR, KIND_U32,
    KIND_U64, KIND_UNIT,
};

thread_local! {
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn scratch(bytes: &[u8]) -> Bytes {
    SCRATCH.with(|cell| {
        let mut buffer = cell.borrow_mut();
        buffer.clear();
        buffer.extend_from_slice(bytes);
        Bytes::from_slice(&buffer)
    })
}

/// Decoded arguments for a module op.
pub struct Args<'a> {
    raw: &'a [Arg],
}

impl<'a> Args<'a> {
    /// # Safety
    /// `raw` must point at `count` initialised [`Arg`]s for `'a`.
    pub unsafe fn new(raw: *const Arg, count: usize) -> Self {
        Self {
            raw: if raw.is_null() || count == 0 {
                &[]
            } else {
                // SAFETY: the caller promises `count` initialised `Arg`s.
                unsafe { std::slice::from_raw_parts(raw, count) }
            },
        }
    }

    pub fn len(&self) -> usize {
        self.raw.len()
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    fn get(&self, index: usize) -> Option<&'a Arg> {
        self.raw.get(index)
    }

    pub fn u32(&self, index: usize) -> u32 {
        self.get(index).map_or(0, |arg| arg.num as u32)
    }

    /// A 64-bit value decoded from a JS `BigInt`.
    pub fn u64(&self, index: usize) -> u64 {
        self.get(index).map_or(0, |arg| arg.wide)
    }

    pub fn f64(&self, index: usize) -> f64 {
        self.get(index).map_or(0.0, |arg| arg.num)
    }

    pub fn bool(&self, index: usize) -> bool {
        self.get(index).is_some_and(|arg| arg.num != 0.0)
    }

    pub fn bytes(&self, index: usize) -> &'a [u8] {
        // SAFETY: a decoded `Bytes` borrows memory that stays live for `'a`.
        self.get(index)
            .map_or(&[], |arg| unsafe { arg.bytes.as_slice() })
    }

    /// The argument's byte range without materialising a slice, for returning it
    /// straight back through [`Ret::bytes_ref`].
    pub fn raw_bytes(&self, index: usize) -> Bytes {
        self.get(index).map_or(Bytes::EMPTY, |arg| arg.bytes)
    }

    pub fn str(&self, index: usize) -> &'a str {
        // SAFETY: same contract as `Args::bytes`.
        self.get(index)
            .map_or("", |arg| unsafe { arg.bytes.as_str() })
    }

    pub fn json(&self, index: usize) -> &'a str {
        self.str(index)
    }
}

/// Writes a module op's result.
pub struct Ret<'a> {
    out: &'a mut Out,
}

impl<'a> Ret<'a> {
    /// # Safety
    /// `out` must be valid for writes for `'a`.
    pub unsafe fn new(out: *mut Out) -> Self {
        // SAFETY: the caller promises `out` is writable for `'a`.
        Self {
            out: unsafe { &mut *out },
        }
    }

    pub fn unit(&mut self) {
        *self.out = Out {
            kind: KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
    }

    pub fn boolean(&mut self, value: bool) {
        self.number(KIND_BOOL, if value { 1.0 } else { 0.0 });
    }

    pub fn u32(&mut self, value: u32) {
        self.number(KIND_U32, value as f64);
    }

    pub fn f64(&mut self, value: f64) {
        self.number(KIND_F64, value);
    }

    pub fn u64(&mut self, value: u64) {
        *self.out = Out {
            kind: KIND_U64,
            num: 0.0,
            wide: value,
            bytes: Bytes::EMPTY,
        };
    }

    pub fn string(&mut self, value: &str) {
        self.slice(KIND_STR, value.as_bytes());
    }

    pub fn json(&mut self, value: &str) {
        self.slice(KIND_JSON, value.as_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.slice(KIND_BYTES, value);
    }

    /// Return bytes the module already owns. The host copies them out before
    /// returning to JS, so this is the same one copy a native `Vec<u8>` return
    /// costs — no scratch round-trip.
    ///
    /// # Safety
    /// `value` must stay readable until the host returns from this call. An
    /// argument's [`Bytes`] qualifies (the JS value is on the stack), as does a
    /// module-owned buffer kept alive until the next op call.
    pub fn bytes_ref(&mut self, value: Bytes) {
        *self.out = Out {
            kind: KIND_BYTES,
            num: 0.0,
            wide: 0,
            bytes: value,
        };
    }

    pub fn error(&mut self, message: &str) {
        self.slice(KIND_ERROR, message.as_bytes());
    }

    fn number(&mut self, kind: u32, num: f64) {
        *self.out = Out {
            kind,
            num,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
    }

    fn slice(&mut self, kind: u32, value: &[u8]) {
        *self.out = Out {
            kind,
            num: 0.0,
            wide: 0,
            bytes: scratch(value),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_decode_each_kind() {
        let text = Bytes::from_slice(b"hello");
        let raw = [
            Arg {
                kind: KIND_U32,
                num: 7.0,
                wide: 0,
                bytes: Bytes::EMPTY,
            },
            Arg {
                kind: KIND_STR,
                num: 0.0,
                wide: 0,
                bytes: text,
            },
            Arg {
                kind: KIND_BOOL,
                num: 1.0,
                wide: 0,
                bytes: Bytes::EMPTY,
            },
        ];
        // SAFETY: `raw` is a local array of initialised args.
        let args = unsafe { Args::new(raw.as_ptr(), raw.len()) };
        assert_eq!(args.u32(0), 7);
        assert_eq!(args.str(1), "hello");
        assert!(args.bool(2));
        assert_eq!(args.len(), 3);
        assert_eq!(args.str(9), "");
    }

    #[test]
    fn ret_copies_into_scratch() {
        let mut raw = Out {
            kind: KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
        // SAFETY: `raw` is a live local `Out`.
        let mut out = unsafe { Ret::new(&mut raw) };
        out.string("payload");
        assert_eq!(raw.kind, KIND_STR);
        // SAFETY: the scratch owning these bytes is still live.
        assert_eq!(unsafe { raw.bytes.as_str() }, "payload");
    }
}
