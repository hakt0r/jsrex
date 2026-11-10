use std::io;

use super::chunk::ChunkedDecoder;
use super::head::BodyKind;

/// Decodes a body from a stream of byte slices into contiguous output, for the
/// paths that must copy (chunked framing, stitched heads, TLS plaintext). Data
/// that is already contiguous is still copied by `push`; the zero-copy path is
/// the plaintext client's, which hands out arena refs directly.
pub struct BodyDecoder {
    kind: Kind,
}

enum Kind {
    Len(usize),
    Eof,
    Chunked(ChunkedDecoder),
}

impl BodyDecoder {
    pub fn new(kind: BodyKind) -> Self {
        let kind = match kind {
            BodyKind::Length(n) => Kind::Len(n),
            BodyKind::Eof => Kind::Eof,
            BodyKind::Chunked => Kind::Chunked(ChunkedDecoder::new()),
        };
        Self { kind }
    }

    /// Feed bytes, returning the decoded output so far and whether the body
    /// ended (content-length reached or the terminating chunk seen).
    pub fn push(&mut self, bytes: &[u8]) -> io::Result<(Vec<u8>, bool)> {
        match &mut self.kind {
            Kind::Len(remaining) => {
                let take = (*remaining).min(bytes.len());
                *remaining -= take;
                Ok((bytes[..take].to_vec(), *remaining == 0))
            }
            Kind::Eof => Ok((bytes.to_vec(), false)),
            Kind::Chunked(decoder) => {
                decoder.push(bytes);
                decoder.take()
            }
        }
    }

    pub fn done(&self) -> bool {
        match &self.kind {
            Kind::Len(remaining) => *remaining == 0,
            Kind::Eof => false,
            Kind::Chunked(decoder) => decoder.done(),
        }
    }

    /// Whether an EOF now means a clean end: an `Eof` body ends at close, a
    /// content-length body only if fully drained, chunked only if terminated.
    pub fn ended_at_eof(&self) -> bool {
        match &self.kind {
            Kind::Eof => true,
            Kind::Len(remaining) => *remaining == 0,
            Kind::Chunked(decoder) => decoder.done(),
        }
    }
}
