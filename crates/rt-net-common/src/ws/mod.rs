//! WebSocket (RFC 6455) core: the opening handshake, a frame codec, message
//! assembly, masking, and permessage-deflate.
//!
//! The client connection and the server's upgrade handling live in
//! `rt-net-client` and `rt-net-server`; both speak frames through this codec.

pub mod assembler;
pub mod frame;
pub mod handshake;
pub mod mask;
pub mod permessage_deflate;

pub use assembler::{close_payload, Assembler, Incoming, WsMessage};
pub use frame::{
    append_message, append_message_rsv1, encode_frame, encode_frame_rsv1, frame_len,
    max_frame_payload, parse_frame, parse_frame_with, write_frame, write_frame_rsv1, Frame,
    WsError, DEFAULT_MAX_MESSAGE, OP_BINARY, OP_CLOSE, OP_CONTINUATION, OP_PING, OP_PONG, OP_TEXT,
};
pub use handshake::{
    accept_headers, accept_headers_with, accept_key, client_key, upgrade_key, upgrade_request,
    Upgrade,
};
pub use permessage_deflate::{server_select, PerMessageDeflate};
