use std::fmt;

use bytes::{Buf, Bytes};

use super::{
    decoder::{ack_header, Decoded, Decoder, DecoderError},
    encoder::{Encoder, EncoderError},
    HeaderField,
};

/// The per-connection QPACK state.
///
/// `h3` ships a complete RFC 9204 codec but its connection plumbing only ever
/// called the stateless entry points. This type owns the dynamic encoder and
/// decoder plus the bytes each direction still has to put on its QPACK stream.
pub(crate) struct QpackState {
    encoder: Encoder,
    decoder: Decoder,
    encoder_out: Vec<u8>,
    decoder_out: Vec<u8>,
    dynamic_blocks: u64,
}

impl QpackState {
    pub(crate) fn new() -> Self {
        Self {
            encoder: Encoder::default(),
            decoder: Decoder::default(),
            encoder_out: Vec::new(),
            decoder_out: Vec::new(),
            dynamic_blocks: 0,
        }
    }

    pub(crate) fn configure_decoder(&mut self, max_size: u64, max_blocked: u64) {
        let size = clamp(max_size);
        let blocked = clamp(max_blocked);
        let _ = self.decoder.set_max_size(size);
        let _ = self.decoder.set_max_blocked(blocked);
    }

    pub(crate) fn configure_encoder(&mut self, max_size: u64, max_blocked: u64) {
        let size = clamp(max_size);
        let blocked = clamp(max_blocked);
        let _ = self.encoder.set_max_size(size);
        let _ = self.encoder.set_max_blocked(blocked);
    }

    pub(crate) fn encode<T, H>(&mut self, stream_id: u64, fields: T) -> Result<(Bytes, u64), EncoderError>
    where
        T: IntoIterator<Item = H>,
        H: AsRef<HeaderField>,
    {
        let mut block = Vec::new();
        let mut instructions = Vec::new();
        let (_, mem_size) = self
            .encoder
            .encode(stream_id, &mut block, &mut instructions, fields)?;
        self.encoder_out.extend_from_slice(&instructions);
        Ok((Bytes::from(block), mem_size))
    }

    pub(crate) fn decode<T: Buf>(
        &mut self,
        encoded: &mut T,
        stream_id: u64,
    ) -> Result<Decoded, DecoderError> {
        let decoded = self.decoder.decode_header(encoded)?;
        if decoded.dyn_ref {
            self.dynamic_blocks += 1;
            ack_header(stream_id, &mut self.decoder_out);
        }
        Ok(decoded)
    }

    pub(crate) fn on_encoder_recv<T: Buf>(&mut self, read: &mut T) -> Result<(), DecoderError> {
        self.decoder.on_encoder_recv(read, &mut self.decoder_out)?;
        Ok(())
    }

    pub(crate) fn on_decoder_recv<T: Buf>(&mut self, read: &mut T) -> Result<(), EncoderError> {
        self.encoder.on_decoder_recv(read)
    }

    pub(crate) fn take_encoder_out(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.encoder_out)
    }

    pub(crate) fn take_decoder_out(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.decoder_out)
    }

    pub(crate) fn decoder_total(&self) -> usize {
        self.decoder.total_inserted()
    }

    pub(crate) fn dynamic_blocks(&self) -> u64 {
        self.dynamic_blocks
    }
}

fn clamp(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

impl fmt::Debug for QpackState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QpackState")
            .field("encoder_pending", &self.encoder_out.len())
            .field("decoder_pending", &self.decoder_out.len())
            .field("decoder_total", &self.decoder_total())
            .field("dynamic_blocks", &self.dynamic_blocks)
            .finish()
    }
}
