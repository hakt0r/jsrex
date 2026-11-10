//! HPACK (RFC 7541), outsourced to `httlib-hpack`.
//!
//! The decoder keeps per-connection dynamic-table state (as the spec requires):
//! the peer may index across the whole connection. The encoder deliberately uses
//! only the static table plus literals without indexing — a bounded subset that
//! never mutates the dynamic table, so it cannot desynchronise from a peer.

use std::io;

/// Flags for the bounded encode subset: Huffman strings, static-table lookup,
/// never insert into the dynamic table.
const ENCODE_FLAGS: u8 = httlib_hpack::Encoder::HUFFMAN_NAME
    | httlib_hpack::Encoder::HUFFMAN_VALUE
    | httlib_hpack::Encoder::BEST_FORMAT;

pub struct Decoder {
    inner: httlib_hpack::Decoder<'static>,
    raw: Vec<(Vec<u8>, Vec<u8>, u8)>,
    block: Vec<u8>,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            inner: httlib_hpack::Decoder::with_dynamic_size(4096),
            raw: Vec::new(),
            block: Vec::new(),
        }
    }

    /// Decode `block` into `out`, reusing both scratch buffers across calls.
    pub fn decode(
        &mut self,
        block: &[u8],
        out: &mut Vec<(Vec<u8>, Vec<u8>)>,
    ) -> io::Result<()> {
        self.block.clear();
        self.block.extend_from_slice(block);
        self.raw.clear();
        self.inner
            .decode(&mut self.block, &mut self.raw)
            .map_err(failed)?;
        out.clear();
        out.extend(self.raw.drain(..).map(|(name, value, _)| (name, value)));
        Ok(())
    }
}

pub struct Encoder {
    inner: httlib_hpack::Encoder<'static>,
}

impl Encoder {
    pub fn new() -> Self {
        Self {
            inner: httlib_hpack::Encoder::with_dynamic_size(4096),
        }
    }

    pub fn encode(&mut self, fields: &[(Vec<u8>, Vec<u8>)]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        for (name, value) in fields {
            let entry = (name.clone(), value.clone(), ENCODE_FLAGS);
            self.inner.encode(entry, &mut out).map_err(failed)?;
        }
        Ok(out)
    }
}

fn failed<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("rt-http h2: HPACK: {e}"),
    )
}
