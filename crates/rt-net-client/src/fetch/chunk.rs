use std::io;

/// Incremental `transfer-encoding: chunked` decoder.
///
/// Framing (`size` lines, `CRLF`s, trailers) is consumed; only decoded body
/// bytes are emitted. Data that spans a chunk boundary or a receive slot is
/// stitched into one owned buffer — the one explicit copy on the chunked path
/// (contracts.md §7); a run wholly inside one slice is still emitted as that
/// slice's bytes, never copied twice.
pub struct ChunkedDecoder {
    raw: Vec<u8>,
    state: State,
}

enum State {
    Size,
    Data(usize),
    DataCrlf(usize),
    Trailers,
    Done,
}

impl ChunkedDecoder {
    pub fn new() -> Self {
        Self {
            raw: Vec::new(),
            state: State::Size,
        }
    }

    pub fn done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.raw.extend_from_slice(bytes);
    }

    /// Decode every complete piece currently buffered. Returns the decoded body
    /// bytes and whether the terminating zero-length chunk has been seen.
    pub fn take(&mut self) -> io::Result<(Vec<u8>, bool)> {
        let mut out = Vec::new();
        loop {
            match self.state {
                State::Done => return Ok((out, true)),
                State::Size => {
                    let Some(line_end) = find_crlf(&self.raw) else {
                        return Ok((out, false));
                    };
                    let size = parse_size(&self.raw[..line_end])?;
                    self.raw.drain(..line_end + 2);
                    self.state = if size == 0 {
                        State::Trailers
                    } else {
                        State::Data(size)
                    };
                }
                State::Data(remaining) => {
                    if self.raw.is_empty() {
                        return Ok((out, false));
                    }
                    let take = remaining.min(self.raw.len());
                    out.extend_from_slice(&self.raw[..take]);
                    self.raw.drain(..take);
                    self.state = if take == remaining {
                        State::DataCrlf(0)
                    } else {
                        State::Data(remaining - take)
                    };
                }
                State::DataCrlf(seen) => {
                    if self.raw.is_empty() {
                        return Ok((out, false));
                    }
                    let expected = if seen == 0 { b'\r' } else { b'\n' };
                    if self.raw[0] != expected {
                        return Err(malformed("bad chunk terminator"));
                    }
                    self.raw.drain(..1);
                    self.state = if seen == 1 {
                        State::Size
                    } else {
                        State::DataCrlf(seen + 1)
                    };
                }
                State::Trailers => {
                    let Some(line_end) = find_crlf(&self.raw) else {
                        return Ok((out, false));
                    };
                    let empty = line_end == 0;
                    self.raw.drain(..line_end + 2);
                    if empty {
                        self.state = State::Done;
                    }
                }
            }
        }
    }
}

fn find_crlf(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|w| w == b"\r\n")
}

fn parse_size(line: &[u8]) -> io::Result<usize> {
    let hex = line.split(|&b| b == b';').next().unwrap_or(line);
    let text = std::str::from_utf8(hex).map_err(|_| malformed("non-ascii chunk size"))?;
    usize::from_str_radix(text.trim(), 16).map_err(|_| malformed("bad chunk size"))
}

fn malformed(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-net fetch: {what}"))
}
