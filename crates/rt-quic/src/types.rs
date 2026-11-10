//! Plain records crossing the JS/native boundary and the h3 task handoff.

use bytes::Bytes;

/// A request whose headers (and body) have been read, waiting to be staged for the
/// JS handler. `id` keys the response channel back to its h3 task.
#[derive(Debug, Clone)]
pub struct StagedRequest {
    pub id: u64,
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A response the JS handler produced, paired with its request id.
#[derive(Debug, Clone)]
pub struct ResponseDescriptor {
    pub id: u64,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Owned bytes, or a `Bytes` whose owner leases arena memory: the send path
    /// reads it in place instead of materializing a `Vec` (CONTRACTS §7).
    pub body: Bytes,
}

/// A single client request.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A client response, fully received.
#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
