use super::*;

const GZIP: u32 = 1;
const ZLIB: u32 = 2;
const RAW: u32 = 3;

fn compress(format: u32, chunks: &[&[u8]]) -> Vec<u8> {
    let mut compressor = Stream::new(0, format).unwrap();
    let mut compressed = Vec::new();
    for chunk in chunks {
        compressed.extend(compressor.push(chunk, false).unwrap());
    }
    compressed.extend(compressor.push(&[], true).unwrap());
    compressed
}

fn decompress(format: u32, compressed: &[u8]) -> io::Result<Vec<u8>> {
    let mut decompressor = Stream::new(MODE_DECOMPRESS, format).unwrap();
    let mut plain = decompressor.push(compressed, true)?;
    assert!(decompressor.done);
    plain.shrink_to_fit();
    Ok(plain)
}

fn round_trip(format: u32, chunks: &[&[u8]]) -> Vec<u8> {
    decompress(format, &compress(format, chunks)).unwrap()
}

#[test]
fn gzip_round_trip() {
    let input = b"the quick brown fox jumps over the lazy dog".repeat(64);
    assert_eq!(round_trip(GZIP, &[&input]), input);
}

#[test]
fn zlib_round_trip() {
    let input = b"the quick brown fox jumps over the lazy dog".repeat(64);
    assert_eq!(round_trip(ZLIB, &[&input]), input);
}

#[test]
fn raw_round_trip() {
    let input = b"the quick brown fox jumps over the lazy dog".repeat(64);
    assert_eq!(round_trip(RAW, &[&input]), input);
}

#[test]
fn gzip_chunked_round_trip() {
    let input = b"chunked compression across many writes".repeat(32);
    let parts: Vec<&[u8]> = input.chunks(7).collect();
    assert_eq!(round_trip(GZIP, &parts), input);
}

#[test]
fn zlib_chunked_round_trip() {
    let input = b"chunked compression across many writes".repeat(32);
    let parts: Vec<&[u8]> = input.chunks(7).collect();
    assert_eq!(round_trip(ZLIB, &parts), input);
}

#[test]
fn gzip_output_is_observable_per_write() {
    let mut compressor = Stream::new(0, GZIP).unwrap();
    let first = compressor.push(b"hello", false).unwrap();
    assert!(!first.is_empty());
}

#[test]
fn unknown_format_is_an_error() {
    assert!(Stream::new(0, 9).is_err());
}

#[test]
fn write_after_finish_is_an_error() {
    let mut compressor = Stream::new(0, RAW).unwrap();
    compressor.push(b"done", true).unwrap();
    assert!(compressor.push(b"more", false).is_err());
}

#[test]
fn decompression_is_incremental() {
    let input = b"incremental decompression across many writes".repeat(64);
    for format in [GZIP, ZLIB, RAW] {
        let compressed = compress(format, &[&input]);
        let mut decompressor = Stream::new(MODE_DECOMPRESS, format).unwrap();
        let mut parts = compressed.chunks(5).peekable();
        let mut plain = Vec::new();
        while let Some(part) = parts.next() {
            plain.extend(decompressor.push(part, parts.peek().is_none()).unwrap());
        }
        assert_eq!(plain, input, "format {format}");
    }
}

#[test]
fn truncated_input_is_an_error() {
    let input = b"truncation must be detected".repeat(16);
    for (format, trailer) in [(GZIP, 8), (ZLIB, 4), (RAW, 3)] {
        let compressed = compress(format, &[&input]);
        let truncated = &compressed[..compressed.len() - trailer];
        assert!(decompress(format, truncated).is_err(), "format {format}");
    }
}

#[test]
fn trailing_input_is_an_error() {
    for format in [GZIP, ZLIB, RAW] {
        let compressed = compress(format, &[b"payload"]);
        let mut padded = compressed.clone();
        padded.extend_from_slice(b"garbage");
        assert!(decompress(format, &padded).is_err(), "format {format}");
    }
}
