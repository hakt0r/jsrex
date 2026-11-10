//! Message assembly: turn frames into whole messages and control events.
//!
//! One [`Assembler`] sits on each side of a connection. It validates the
//! fragmentation rules, reassembles a fragmented data message, decodes control
//! frames, and enforces the configured message-size limit. Interleaved control
//! frames are allowed while a data message is in flight, exactly as RFC 6455
//! requires.

use super::frame::{
    parse_frame_capped, Frame, WsError, OP_BINARY, OP_CLOSE, OP_CONTINUATION, OP_PING, OP_PONG,
    OP_TEXT,
};
use super::permessage_deflate;

/// A complete application message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

impl WsMessage {
    /// The message opcode on the wire.
    pub fn opcode(&self) -> u8 {
        match self {
            WsMessage::Text(_) => OP_TEXT,
            WsMessage::Binary(_) => OP_BINARY,
        }
    }

    /// The payload length in bytes.
    pub fn len(&self) -> usize {
        match self {
            WsMessage::Text(s) => s.len(),
            WsMessage::Binary(b) => b.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_text(&self) -> bool {
        matches!(self, WsMessage::Text(_))
    }

    /// The text payload, or `None` for a binary message.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            WsMessage::Text(s) => Some(s),
            WsMessage::Binary(_) => None,
        }
    }

    /// The raw payload bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            WsMessage::Text(s) => s.as_bytes(),
            WsMessage::Binary(b) => b,
        }
    }
}

/// A decoded inbound event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Message(WsMessage),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close { code: Option<u16>, reason: String },
}

/// The stateful frame→message reassembler.
pub struct Assembler {
    expect_mask: bool,
    max_message: usize,
    deflate: bool,
    frag: Option<Fragment>,
}

struct Fragment {
    opcode: u8,
    compressed: bool,
    data: Vec<u8>,
}

impl Assembler {
    /// A server-side assembler (inbound frames must be masked).
    pub fn for_server(max_message: usize) -> Self {
        Self::new(true, max_message)
    }

    /// A client-side assembler (inbound frames must not be masked).
    pub fn for_client(max_message: usize) -> Self {
        Self::new(false, max_message)
    }

    pub fn new(expect_mask: bool, max_message: usize) -> Self {
        Self {
            expect_mask,
            max_message,
            deflate: false,
            frag: None,
        }
    }

    /// Enable RFC 7692 message decompression for this connection.
    pub fn enable_deflate(&mut self, enabled: bool) {
        self.deflate = enabled;
    }

    /// Decode every complete frame at the front of `buf`, appending events to
    /// `out` and returning how many bytes were consumed.
    pub fn feed(&mut self, buf: &[u8], out: &mut Vec<Incoming>) -> Result<usize, WsError> {
        let mut pos = 0;
        let cap = self.frame_cap();
        while let Some((frame, used)) =
            parse_frame_capped(&buf[pos..], self.expect_mask, self.deflate, cap)?
        {
            pos += used;
            self.apply(frame, out)?;
        }
        Ok(pos)
    }

    /// The largest wire payload accepted for one frame. A compressed frame may
    /// exceed the message limit by deflate's small overhead.
    fn frame_cap(&self) -> usize {
        if self.deflate {
            return self
                .max_message
                .saturating_add(self.max_message / 8)
                .saturating_add(1024);
        }
        self.max_message
    }

    fn apply(&mut self, frame: Frame, out: &mut Vec<Incoming>) -> Result<(), WsError> {
        match frame.opcode {
            OP_PING => {
                out.push(Incoming::Ping(frame.payload));
                Ok(())
            }
            OP_PONG => {
                out.push(Incoming::Pong(frame.payload));
                Ok(())
            }
            OP_CLOSE => {
                out.push(parse_close(&frame.payload)?);
                Ok(())
            }
            OP_TEXT | OP_BINARY => self.data(frame, out),
            OP_CONTINUATION => self.continuation(frame, out),
            _ => Err(WsError::Protocol("unknown opcode".into())),
        }
    }

    fn data(&mut self, frame: Frame, out: &mut Vec<Incoming>) -> Result<(), WsError> {
        if self.frag.is_some() {
            return Err(WsError::Protocol(
                "a new data frame arrived before the fragmented message finished".into(),
            ));
        }
        if frame.fin {
            let message = self.assemble(frame.opcode, frame.payload, frame.rsv1)?;
            out.push(Incoming::Message(message));
            return Ok(());
        }
        if frame.payload.len() > self.max_message {
            return Err(WsError::TooLarge(frame.payload.len()));
        }
        self.frag = Some(Fragment {
            opcode: frame.opcode,
            compressed: frame.rsv1,
            data: frame.payload,
        });
        Ok(())
    }

    fn continuation(&mut self, frame: Frame, out: &mut Vec<Incoming>) -> Result<(), WsError> {
        if frame.rsv1 {
            return Err(WsError::Protocol(
                "continuation frame must not set RSV1".into(),
            ));
        }
        let Some(frag) = self.frag.as_mut() else {
            return Err(WsError::Protocol(
                "continuation frame without a started message".into(),
            ));
        };
        frag.data.extend_from_slice(&frame.payload);
        if frag.data.len() > self.max_message {
            return Err(WsError::TooLarge(frag.data.len()));
        }
        if frame.fin {
            if let Some(frag) = self.frag.take() {
                let message = self.assemble(frag.opcode, frag.data, frag.compressed)?;
                out.push(Incoming::Message(message));
            }
        }
        Ok(())
    }

    fn assemble(&self, opcode: u8, data: Vec<u8>, compressed: bool) -> Result<WsMessage, WsError> {
        let data = if compressed {
            permessage_deflate::decompress(&data, self.max_message)?
        } else {
            data
        };
        if data.len() > self.max_message {
            return Err(WsError::TooLarge(data.len()));
        }
        finish(opcode, data)
    }
}

fn finish(opcode: u8, data: Vec<u8>) -> Result<WsMessage, WsError> {
    match opcode {
        OP_TEXT => String::from_utf8(data)
            .map(WsMessage::Text)
            .map_err(|_| WsError::InvalidUtf8),
        OP_BINARY => Ok(WsMessage::Binary(data)),
        _ => Err(WsError::Protocol("not a data opcode".into())),
    }
}

fn parse_close(payload: &[u8]) -> Result<Incoming, WsError> {
    match payload.len() {
        0 => Ok(Incoming::Close {
            code: None,
            reason: String::new(),
        }),
        1 => Err(WsError::Protocol(
            "close frame payload of one byte is invalid".into(),
        )),
        _ => {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            validate_close_code(code)?;
            let reason = std::str::from_utf8(&payload[2..])
                .map_err(|_| WsError::InvalidUtf8)?
                .to_string();
            Ok(Incoming::Close {
                code: Some(code),
                reason,
            })
        }
    }
}

fn validate_close_code(code: u16) -> Result<(), WsError> {
    let valid = (1000..=1003).contains(&code)
        || (1007..=1014).contains(&code)
        || (3000..=4999).contains(&code);
    if valid {
        Ok(())
    } else {
        Err(WsError::Protocol(format!("invalid close code {code}")))
    }
}

/// The payload of a close frame: a status code (when given) plus a UTF-8 reason.
pub fn close_payload(code: Option<u16>, reason: &str) -> Vec<u8> {
    match code {
        None => Vec::new(),
        Some(code) => {
            let mut out = Vec::with_capacity(2 + reason.len());
            out.extend_from_slice(&code.to_be_bytes());
            out.extend_from_slice(reason.as_bytes());
            out
        }
    }
}
