/// A bounded cursor over a caller-provided slice. Writes past the end are
/// dropped; callers size the slice with [`Response::encoded_len`], so a
/// well-behaved write never truncates.
///
/// [`Response::encoded_len`]: super::Response::encoded_len
pub struct Cursor<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Cursor { buf, pos: 0 }
    }

    pub fn len(&self) -> usize {
        self.pos
    }

    pub fn put(&mut self, bytes: &[u8]) {
        let end = (self.pos + bytes.len()).min(self.buf.len());
        let n = end - self.pos;
        self.buf[self.pos..end].copy_from_slice(&bytes[..n]);
        self.pos = end;
    }

    pub fn put_uint(&mut self, n: u64) {
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        if n == 0 {
            self.put(b"0");
            return;
        }
        let mut n = n;
        while n > 0 {
            i -= 1;
            tmp[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        let len = tmp.len() - i;
        let bytes = tmp;
        self.put(&bytes[i..i + len]);
    }
}
