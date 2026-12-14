use super::*;

/// Stage a request whose head was stitched in `conn.inbuf` (or parsed from the
/// HTTP/2 state machine): the metadata is materialized, not arena-referenced.
pub(crate) fn staged(
    conn: &Conn,
    req: rt_net::Request<'_>,
    body: BodySource,
    body_stream: Option<u32>,
    lease: Option<BodyLease>,
) -> StagedRequest {
    StagedRequest {
        conn: conn.id,
        raw_head: None,
        head_len: 0,
        head_slot: None,
        url: req.target().to_string(),
        method: req.method().as_str().to_string(),
        headers: req
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v).into_owned()))
            .collect(),
        is_head: req.method().as_str().eq_ignore_ascii_case("HEAD"),
        trailers: Vec::new(),
        body,
        body_stream,
        keep_alive: req.keep_alive(),
        h2: false,
        lease,
    }
}


pub(crate) fn buffer_head(conn: &mut Conn, bytes: &[u8]) -> bool {
    if conn.inbuf.len().saturating_add(bytes.len()) <= MAX_HEAD {
        conn.inbuf.extend_from_slice(bytes);
        return true;
    }
    conn.inbuf.clear();
    false
}
