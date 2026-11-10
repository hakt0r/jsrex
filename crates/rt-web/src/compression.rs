use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::io::Write;

use flate2::write::{DeflateEncoder, GzDecoder, GzEncoder, ZlibEncoder};
use flate2::{Compression, Decompress, DecompressError, FlushDecompress, Status};

use crate::failed;

const MODE_DECOMPRESS: u32 = 1;
const OUT_CHUNK: usize = 32 * 1024;

thread_local! {
    static COMPRESSION: RefCell<CompressionState> = RefCell::new(CompressionState::default());
}

pub(crate) fn op_web_compress_new(mode: u32, format: u32) -> Result<u32, io::Error> {
    let stream = Stream::new(mode, format)?;
    Ok(COMPRESSION.with(|cell| cell.borrow_mut().insert(stream)))
}

pub(crate) fn op_web_compress_write(
    id: u32,
    chunk: &[u8],
    finish: bool,
) -> Result<Vec<u8>, io::Error> {
    COMPRESSION.with(|cell| {
        let mut store = cell.borrow_mut();
        let stream = store.streams.get_mut(&id).ok_or_else(|| unknown(id))?;
        stream.push(chunk, finish)
    })
}

pub(crate) fn op_web_compress_dispose(id: u32) -> bool {
    COMPRESSION.with(|cell| cell.borrow_mut().streams.remove(&id).is_some())
}

fn unknown(id: u32) -> io::Error {
    failed(&format!("unknown compression stream {id}"))
}

fn corrupt(error: DecompressError) -> io::Error {
    failed(&format!("corrupt compressed stream: {error}"))
}

fn push_out<C: Coder>(coder: &mut C, chunk: &[u8], finish: bool) -> io::Result<Vec<u8>> {
    write_all(coder, chunk)?;
    if finish {
        coder.try_finish()?;
    } else {
        coder.flush()?;
    }
    Ok(std::mem::take(coder.sink()))
}

// A decoder that has already reached stream end stops consuming: trailing bytes
// leave `n == 0`, which is a trailing-data error rather than std's anonymous
// WriteZero. Encoders always make progress, so the loop is safe for both.
fn write_all<C: Write>(coder: &mut C, chunk: &[u8]) -> io::Result<()> {
    let mut written = 0;
    while written < chunk.len() {
        let n = coder.write(&chunk[written..])?;
        if n == 0 {
            return Err(failed("compressed stream has trailing data"));
        }
        written += n;
    }
    Ok(())
}

#[derive(Default)]
struct CompressionState {
    streams: HashMap<u32, Stream>,
    next_id: u32,
}

impl CompressionState {
    fn insert(&mut self, stream: Stream) -> u32 {
        self.next_id += 1;
        self.streams.insert(self.next_id, stream);
        self.next_id
    }
}

struct Stream {
    codec: Codec,
    done: bool,
}

impl Stream {
    fn new(mode: u32, format: u32) -> Result<Self, io::Error> {
        Ok(Stream {
            codec: Codec::new(mode, format)?,
            done: false,
        })
    }

    fn push(&mut self, chunk: &[u8], finish: bool) -> Result<Vec<u8>, io::Error> {
        if self.done {
            return Err(failed("compression stream is already finished"));
        }
        self.done = finish;
        self.codec.push(chunk, finish)
    }
}

enum Codec {
    CompressGzip(GzEncoder<Vec<u8>>),
    CompressZlib(ZlibEncoder<Vec<u8>>),
    CompressRaw(DeflateEncoder<Vec<u8>>),
    DecompressGzip(GzDecoder<Vec<u8>>),
    DecompressZlib(Inflater),
    DecompressRaw(Inflater),
}

impl Codec {
    fn new(mode: u32, format: u32) -> Result<Self, io::Error> {
        let level = Compression::default();
        match (mode == MODE_DECOMPRESS, format) {
            (false, 1) => Ok(Codec::CompressGzip(GzEncoder::new(Vec::new(), level))),
            (false, 2) => Ok(Codec::CompressZlib(ZlibEncoder::new(Vec::new(), level))),
            (false, 3) => Ok(Codec::CompressRaw(DeflateEncoder::new(Vec::new(), level))),
            (true, 1) => Ok(Codec::DecompressGzip(GzDecoder::new(Vec::new()))),
            (true, 2) => Ok(Codec::DecompressZlib(Inflater::new(true))),
            (true, 3) => Ok(Codec::DecompressRaw(Inflater::new(false))),
            _ => Err(failed("unsupported compression format")),
        }
    }

    fn push(&mut self, chunk: &[u8], finish: bool) -> Result<Vec<u8>, io::Error> {
        match self {
            Codec::CompressGzip(coder) => push_out(coder, chunk, finish),
            Codec::CompressZlib(coder) => push_out(coder, chunk, finish),
            Codec::CompressRaw(coder) => push_out(coder, chunk, finish),
            Codec::DecompressGzip(coder) => push_out(coder, chunk, finish),
            Codec::DecompressZlib(inflater) => inflater.push(chunk, finish),
            Codec::DecompressRaw(inflater) => inflater.push(chunk, finish),
        }
    }
}

// `Decompress` only reports `Status::StreamEnd` once the final block (and, for
// zlib, the ADLER32 trailer) has been consumed; the write-based decoders swallow
// that signal, so truncated input would otherwise finish successfully.
struct Inflater {
    inner: Decompress,
    sink: Vec<u8>,
    pending: Vec<u8>,
    ended: bool,
}

impl Inflater {
    fn new(zlib_header: bool) -> Self {
        Inflater {
            inner: Decompress::new(zlib_header),
            sink: Vec::new(),
            pending: Vec::new(),
            ended: false,
        }
    }

    fn push(&mut self, chunk: &[u8], finish: bool) -> io::Result<Vec<u8>> {
        self.pending.extend_from_slice(chunk);
        self.consume()?;
        if self.ended && !self.pending.is_empty() {
            return Err(failed("compressed stream has trailing data"));
        }
        if finish {
            self.drain_remaining()?;
            if !self.ended {
                return Err(failed("compressed stream is truncated"));
            }
        }
        Ok(std::mem::take(&mut self.sink))
    }

    fn consume(&mut self) -> io::Result<()> {
        let mut offset = 0;
        while offset < self.pending.len() && !self.ended {
            self.ensure_spare();
            let before_in = self.inner.total_in();
            let before_out = self.sink.len();
            let status = self
                .inner
                .decompress_vec(
                    &self.pending[offset..],
                    &mut self.sink,
                    FlushDecompress::None,
                )
                .map_err(corrupt)?;
            let consumed = (self.inner.total_in() - before_in) as usize;
            offset += consumed;
            if status == Status::StreamEnd {
                self.ended = true;
            } else if consumed == 0 && self.sink.len() == before_out {
                break;
            }
        }
        self.pending.drain(..offset);
        Ok(())
    }

    fn drain_remaining(&mut self) -> io::Result<()> {
        while !self.ended {
            self.ensure_spare();
            let before_out = self.sink.len();
            let status = self
                .inner
                .decompress_vec(&[], &mut self.sink, FlushDecompress::Finish)
                .map_err(corrupt)?;
            if status == Status::StreamEnd {
                self.ended = true;
            } else if self.sink.len() == before_out {
                break;
            }
        }
        Ok(())
    }

    fn ensure_spare(&mut self) {
        if self.sink.len() == self.sink.capacity() {
            self.sink.reserve(OUT_CHUNK);
        }
    }
}

trait Coder: Write {
    fn sink(&mut self) -> &mut Vec<u8>;
    fn try_finish(&mut self) -> io::Result<()>;
}

impl Coder for GzEncoder<Vec<u8>> {
    fn sink(&mut self) -> &mut Vec<u8> {
        self.get_mut()
    }

    fn try_finish(&mut self) -> io::Result<()> {
        GzEncoder::try_finish(self)
    }
}

impl Coder for ZlibEncoder<Vec<u8>> {
    fn sink(&mut self) -> &mut Vec<u8> {
        self.get_mut()
    }

    fn try_finish(&mut self) -> io::Result<()> {
        ZlibEncoder::try_finish(self)
    }
}

impl Coder for DeflateEncoder<Vec<u8>> {
    fn sink(&mut self) -> &mut Vec<u8> {
        self.get_mut()
    }

    fn try_finish(&mut self) -> io::Result<()> {
        DeflateEncoder::try_finish(self)
    }
}

impl Coder for GzDecoder<Vec<u8>> {
    fn sink(&mut self) -> &mut Vec<u8> {
        self.get_mut()
    }

    fn try_finish(&mut self) -> io::Result<()> {
        GzDecoder::try_finish(self)
    }
}

#[cfg(test)]
#[path = "compression/tests.rs"]
mod tests;
