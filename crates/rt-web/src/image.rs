use std::io::{self, Cursor};

use jpeg_decoder::PixelFormat;
use serde::Serialize;

use crate::failed;

const MAX_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_BYTES: usize = 256 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = &[0xff, 0xd8, 0xff];

#[derive(Serialize)]
pub(crate) struct DecodedImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

pub(crate) fn op_web_image_decode(bytes: &[u8]) -> Result<DecodedImage, io::Error> {
    if bytes.starts_with(PNG_SIGNATURE) {
        decode_png(bytes)
    } else if bytes.starts_with(JPEG_SIGNATURE) {
        decode_jpeg(bytes)
    } else {
        Err(unsupported(bytes))
    }
}

fn unsupported(bytes: &[u8]) -> io::Error {
    match detected_format(bytes) {
        Some(format) => failed(&format!(
            "unsupported image format {format} (expected PNG or JPEG)"
        )),
        None => failed("unsupported image format (expected PNG or JPEG)"),
    }
}

fn detected_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("GIF")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("WebP")
    } else if bytes.starts_with(b"BM") {
        Some("BMP")
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("ICO")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("TIFF")
    } else {
        None
    }
}

fn decode_png(bytes: &[u8]) -> Result<DecodedImage, io::Error> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(png_error)?;
    let width = reader.info().width;
    let height = reader.info().height;
    let pixels = checked_pixels(width, height)?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| failed("PNG dimensions overflow"))?;
    let mut raw = vec![0u8; size];
    let frame = reader.next_frame(&mut raw).map_err(png_error)?;
    let rgba = png_rgba(&raw[..frame.buffer_size()], frame.color_type, pixels)?;
    Ok(DecodedImage {
        width,
        height,
        pixels: rgba,
    })
}

fn decode_jpeg(bytes: &[u8]) -> Result<DecodedImage, io::Error> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    decoder.set_max_decoding_buffer_size(MAX_BYTES);
    decoder.read_info().map_err(jpeg_error)?;
    let info = decoder
        .info()
        .ok_or_else(|| failed("invalid JPEG: missing frame info"))?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    let pixels = checked_pixels(width, height)?;
    let raw = decoder.decode().map_err(jpeg_error)?;
    let rgba = jpeg_rgba(&raw, info.pixel_format, pixels)?;
    Ok(DecodedImage {
        width,
        height,
        pixels: rgba,
    })
}

fn checked_pixels(width: u32, height: u32) -> Result<usize, io::Error> {
    if width == 0 || height == 0 {
        return Err(failed("image has no pixels"));
    }
    let count = u64::from(width) * u64::from(height);
    if count > MAX_PIXELS {
        return Err(failed(&format!(
            "image dimensions {width}x{height} exceed the {MAX_PIXELS}-pixel limit"
        )));
    }
    usize::try_from(count).map_err(|_| failed("image dimensions overflow"))
}

fn exact(raw: &[u8], len: usize) -> Result<&[u8], io::Error> {
    raw.get(..len)
        .ok_or_else(|| failed("decoded image buffer is too small"))
}

fn png_error(error: png::DecodingError) -> io::Error {
    failed(&format!("invalid PNG: {error}"))
}

fn jpeg_error(error: jpeg_decoder::Error) -> io::Error {
    failed(&format!("invalid JPEG: {error}"))
}

fn png_rgba(raw: &[u8], color: png::ColorType, pixels: usize) -> Result<Vec<u8>, io::Error> {
    match color {
        png::ColorType::Rgba => Ok(exact(raw, pixels * 4)?.to_vec()),
        png::ColorType::Rgb => Ok(expand_rgb(exact(raw, pixels * 3)?)),
        png::ColorType::GrayscaleAlpha => Ok(expand_ga(exact(raw, pixels * 2)?)),
        png::ColorType::Grayscale => Ok(expand_luma(exact(raw, pixels)?)),
        png::ColorType::Indexed => Err(failed("unsupported indexed PNG")),
    }
}

fn jpeg_rgba(raw: &[u8], format: PixelFormat, pixels: usize) -> Result<Vec<u8>, io::Error> {
    match format {
        PixelFormat::L8 => Ok(expand_luma(exact(raw, pixels)?)),
        PixelFormat::L16 => Ok(expand_luma16(exact(raw, pixels * 2)?)),
        PixelFormat::RGB24 => Ok(expand_rgb(exact(raw, pixels * 3)?)),
        PixelFormat::CMYK32 => Ok(expand_cmyk(exact(raw, pixels * 4)?)),
    }
}

fn expand_rgb(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() / 3 * 4);
    for px in raw.as_chunks::<3>().0 {
        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    out
}

fn expand_luma(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() * 4);
    for &value in raw {
        out.extend_from_slice(&[value, value, value, 255]);
    }
    out
}

fn expand_luma16(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() / 2 * 4);
    for px in raw.as_chunks::<2>().0 {
        let value = (u16::from_ne_bytes([px[0], px[1]]) >> 8) as u8;
        out.extend_from_slice(&[value, value, value, 255]);
    }
    out
}

fn expand_ga(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() * 2);
    for px in raw.as_chunks::<2>().0 {
        out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
    }
    out
}

// `jpeg-decoder` emits Adobe CMYK values already inverted (255 - stored), i.e.
// actual ink coverage, so RGB is (255 - C) * (255 - K) / 255.
fn expand_cmyk(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        let black = 255 - u16::from(px[3]);
        let red = (255 - u16::from(px[0])) * black / 255;
        let green = (255 - u16::from(px[1])) * black / 255;
        let blue = (255 - u16::from(px[2])) * black / 255;
        out.extend_from_slice(&[red as u8, green as u8, blue as u8, 255]);
    }
    out
}
