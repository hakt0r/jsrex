//! An aligned read cursor for D-Bus demarshalling.
//!
//! Every read applies the type's wire alignment first, so a caller never has to
//! track offsets; a read past the end is a value, never a panic.

use std::io;

use super::{malformed, truncated};

pub struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, position: 0 }
    }

    pub fn done(&self) -> bool {
        self.position >= self.bytes.len()
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn align(&mut self, to: usize) -> io::Result<()> {
        self.position = self.position.div_ceil(to) * to;
        self.bounds()
    }

    pub fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn u32(&mut self) -> io::Result<u32> {
        self.align(4)?;
        let bytes = self.take(4)?;
        bytes
            .try_into()
            .map(u32::from_le_bytes)
            .map_err(|_| malformed())
    }

    pub fn u64(&mut self) -> io::Result<u64> {
        self.align(8)?;
        let bytes = self.take(8)?;
        bytes
            .try_into()
            .map(u64::from_le_bytes)
            .map_err(|_| malformed())
    }

    pub fn string(&mut self) -> io::Result<String> {
        let length = self.u32()? as usize;
        let bytes = self.take(length)?;
        self.take(1)?;
        text(bytes)
    }

    pub fn signature(&mut self) -> io::Result<String> {
        let length = self.u8()? as usize;
        let bytes = self.take(length)?;
        self.take(1)?;
        text(bytes)
    }

    fn take(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let end = self.position.checked_add(length).ok_or_else(truncated)?;
        let slice = self.bytes.get(self.position..end).ok_or_else(truncated)?;
        self.position = end;
        Ok(slice)
    }

    fn bounds(&self) -> io::Result<()> {
        if self.position <= self.bytes.len() {
            Ok(())
        } else {
            Err(truncated())
        }
    }
}

fn text(bytes: &[u8]) -> io::Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| malformed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_reads_its_length_prefix_and_terminator() {
        let mut reader = Reader::new(&[3, 0, 0, 0, b'a', b'b', b'c', 0]);
        assert_eq!(reader.string().expect("string"), "abc");
        assert!(reader.done());
    }

    #[test]
    fn a_u32_after_a_byte_is_aligned() {
        let mut reader = Reader::new(&[0xff, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(reader.u8().expect("byte"), 0xff);
        assert_eq!(reader.u32().expect("u32"), 1);
    }

    #[test]
    fn reading_past_the_end_is_an_error() {
        let mut reader = Reader::new(&[1, 2]);
        assert!(reader.string().is_err());
    }
}
