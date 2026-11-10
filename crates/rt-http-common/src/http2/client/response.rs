//! Client-side request/response records and the response-header splitter.

/// A request to send: the HPACK field block (`:method`, `:scheme`, `:authority`,
/// `:path` plus caller headers) and the body bytes.
pub struct H2Request {
    pub fields: Vec<(Vec<u8>, Vec<u8>)>,
    pub body: Vec<u8>,
}

/// A completed HTTP/2 response.
pub struct H2Response {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The response head, available mid-stream in streaming mode.
pub struct H2Head {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}

/// Split decoded response fields into `(status, headers)`, dropping the pseudo
/// headers (`:status` is read for the code; the rest are informational).
pub fn split_response(fields: Vec<(Vec<u8>, Vec<u8>)>) -> (u16, Vec<(String, String)>) {
    let mut status = 0u16;
    let mut headers = Vec::new();
    for (name, value) in fields {
        if name == b":status" {
            status = std::str::from_utf8(&value)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if name.first() != Some(&b':') {
            headers.push((
                String::from_utf8_lossy(&name).into_owned(),
                String::from_utf8_lossy(&value).into_owned(),
            ));
        }
    }
    (status, headers)
}
