//! HTTP/1.1 message types, parsed in place (ADR-0002).
//!
//! [`parse_request`] runs [`httparse`] directly over the caller's slice — for a
//! server that slice is a registered arena slot, so a request is read where the
//! kernel wrote it. The returned [`Request`] *borrows* that slice: method,
//! target and header names/values are `&'a` into it. A content-length body is a
//! borrow too; a chunked body is decoded and owned because the handler needs the
//! contiguous bytes. If a request must outlive the buffer, [`Request::to_owned`]
//! performs the one explicit, named copy.
//!
//! Responses are serialized with [`Response::write_to`] straight into a mutable
//! slice (again, an arena slot) — not into a `Vec` and then copied.

mod chunked;
mod headers;
mod method;
mod request;
mod response;

/// Maximum number of headers `httparse` will accept in one message.
pub const MAX_HEADERS: usize = 128;

pub use chunked::MAX_CHUNKED_BODY;
pub use headers::{Headers, RequestHeaders};
pub use method::{Method, Version};
pub use request::{parse_request, OwnedRequest, ParseError, Request};
pub use response::{parse_response, reason_phrase, Response, ResponseView};

pub use response::Cursor;
