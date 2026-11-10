use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use rt_ring::Reactor;

use crate::http::{parse_request, parse_response, Headers, Method, Response};
use crate::ops;
use crate::sse::ServerSentEvent;
use crate::url::Url;

use super::run;

#[test]
fn op_names_are_namespaced_and_unique() {
    for op in ops::ALL {
        assert!(op.starts_with("op_net_"), "bad prefix: {op}");
    }
    let mut seen = ops::ALL.to_vec();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
}

#[test]
fn headers_are_case_insensitive_and_ordered() {
    let mut h = Headers::new();
    h.append("Content-Type", "text/plain");
    h.append("Set-Cookie", "a=1");
    h.append("Set-Cookie", "b=2");

    assert_eq!(h.get_str("content-type"), Some("text/plain"));
    assert_eq!(h.get_str("CONTENT-TYPE"), Some("text/plain"));
    let cookies: Vec<&[u8]> = h.get_all("set-cookie").collect();
    assert_eq!(cookies, vec![b"a=1".as_slice(), b"b=2".as_slice()]);
    assert!(h.contains("set-cookie"));

    h.insert("content-type", "application/json");
    assert_eq!(h.get_str("content-type"), Some("application/json"));
    assert_eq!(h.iter().filter(|(k, _)| *k == "Set-Cookie").count(), 2);
}

/// The request lives in an arena; the parsed slices must point *into* the arena,
/// not into a copy.
#[test]
fn parse_a_request_in_an_arena_without_copying() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let arena = reactor.register_arena(4096, 8).expect("register arena");
        let raw = b"POST /submit?q=1 HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nhello";

        // Write the message into arena slot 0. (The runtime — or JS, through the
        // arena's ArrayBuffer view — writes bytes here.)
        {
            let base = reactor.arena_ptr(arena) as *mut u8;
            // SAFETY: `raw.len()` fits in slot 0 of a 4096-byte arena.
            unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), base, raw.len()) };
        }

        let arena_bytes = reactor.arena(arena);
        let (req, used) = parse_request(&arena_bytes[..raw.len()])
            .expect("parse")
            .expect("complete");
        assert_eq!(used, raw.len());
        assert_eq!(req.method().as_str(), "POST");
        assert_eq!(req.target(), "/submit?q=1");
        assert_eq!(req.body(), b"hello");

        // Every borrowed slice must alias the arena, i.e. no copy was made.
        let start = arena_bytes.as_ptr() as usize;
        let end = start + arena_bytes.len();
        let in_arena = |p: *const u8| {
            let p = p as usize;
            p >= start && p < end
        };
        assert!(
            in_arena(req.target().as_ptr()),
            "target points outside arena"
        );
        assert!(in_arena(req.body().as_ptr()), "body points outside arena");
        assert!(
            in_arena(req.headers().get("host").unwrap().as_ptr()),
            "header value points outside arena"
        );
        let req_arena = req.body().as_ptr() as usize - start;
        assert_eq!(
            req_arena,
            raw.len() - 5,
            "body sits at its place in the arena"
        );
    });
}

#[test]
fn parse_a_real_request() {
    let raw = b"GET /hello?x=1 HTTP/1.1\r\n\
                Host: example.com\r\n\
                Accept: */*\r\n\
                Content-Length: 5\r\n\
                \r\n\
                world";
    let (req, used) = parse_request(raw).expect("parse").expect("complete");
    assert_eq!(used, raw.len());
    assert_eq!(req.method(), &Method::Get);
    assert_eq!(req.target(), "/hello?x=1");
    assert_eq!(req.path(), "/hello");
    assert_eq!(req.query(), Some("x=1"));
    assert_eq!(req.version(), crate::Version::Http11);
    assert_eq!(req.headers().get_str("host"), Some("example.com"));
    assert_eq!(req.headers().get_str("HOST"), Some("example.com"));
    assert_eq!(req.body(), b"world");
    assert!(req.keep_alive());
}

#[test]
fn partial_request_waits_for_more_bytes() {
    let partial = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc";
    assert!(parse_request(partial).expect("no error").is_none());

    let mut full = partial.to_vec();
    full.extend_from_slice(b"defghij");
    let (req, used) = parse_request(&full).expect("parse").expect("complete");
    assert_eq!(used, full.len());
    assert_eq!(req.body(), b"abcdefghij");
}

#[test]
fn to_owned_copies_explicitly_and_survives_the_buffer() {
    let owned = {
        let raw = b"POST /x HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\nhi";
        let (req, _) = parse_request(raw).unwrap().unwrap();
        req.to_owned()
    };
    assert_eq!(owned.method, "POST");
    assert_eq!(owned.target, "/x");
    assert_eq!(owned.body, b"hi");
    assert_eq!(owned.headers.get_str("host"), Some("h"));
}

#[test]
fn http10_defaults_to_close() {
    let raw = b"GET / HTTP/1.0\r\nHost: x\r\n\r\n";
    let (req, _) = parse_request(raw).unwrap().unwrap();
    assert!(!req.keep_alive(), "HTTP/1.0 closes unless keep-alive");
}

#[test]
fn parse_a_chunked_request_body() {
    let raw = b"POST /upload HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n\
                5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
    let (req, used) = parse_request(raw).expect("parse").expect("complete");
    assert_eq!(used, raw.len());
    assert_eq!(req.body(), b"hello world");
    assert_eq!(req.body_str(), "hello world");
    assert!(req.body_ref().is_none(), "a decoded body is not a borrow");
    let head_len = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert_eq!(req.head_len(), head_len);
}

#[test]
fn chunked_request_waits_for_every_fragment() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n\
                a\r\n0123456789\r\n0\r\n\r\n";
    for end in 0..raw.len() {
        assert!(
            parse_request(&raw[..end]).expect("no error").is_none(),
            "prefix {end} must be incomplete"
        );
    }
    let (req, used) = parse_request(raw).expect("parse").expect("complete");
    assert_eq!(used, raw.len());
    assert_eq!(req.body(), b"0123456789");
}

#[test]
fn chunk_extensions_and_trailers_are_accepted() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: gzip, Chunked\r\n\r\n\
                5;name=value\r\nhello\r\n0;done\r\nX-Checksum: abc\r\nX-Empty:\r\n\r\n";
    let (req, used) = parse_request(raw).expect("parse").expect("complete");
    assert_eq!(used, raw.len());
    assert_eq!(req.body(), b"hello");
    assert_eq!(
        req.headers().get_str("transfer-encoding"),
        Some("gzip, Chunked")
    );
}

#[test]
fn a_chunked_request_pipelines_with_the_next_request() {
    let first =
        b"POST /one HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
    let second = b"GET /two HTTP/1.1\r\nHost: x\r\n\r\n";
    let mut raw = first.to_vec();
    raw.extend_from_slice(second);

    let (req, used) = parse_request(&raw).expect("parse").expect("complete");
    assert_eq!(used, first.len());
    assert_eq!(req.body(), b"abc");

    let (next, used_next) = parse_request(&raw[used..])
        .expect("parse next")
        .expect("next complete");
    assert_eq!(used_next, second.len());
    assert_eq!(next.target(), "/two");
    assert_eq!(next.body(), b"");
}

#[test]
fn chunked_with_content_length_is_rejected_as_smuggling() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n0\r\n\r\n";
    assert!(matches!(
        parse_request(raw),
        Err(crate::ParseError::Malformed(_))
    ));
}

#[test]
fn malformed_chunk_framing_is_rejected() {
    let bad_hex =
        b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n0\r\n\r\n";
    assert!(matches!(
        parse_request(bad_hex),
        Err(crate::ParseError::Malformed(_))
    ));

    let missing_crlf =
        b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhelloXX";
    assert!(matches!(
        parse_request(missing_crlf),
        Err(crate::ParseError::Malformed(_))
    ));

    let bad_trailer = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nnot-a-header\r\n\r\n";
    assert!(matches!(
        parse_request(bad_trailer),
        Err(crate::ParseError::Malformed(_))
    ));
}

#[test]
fn oversized_chunk_is_rejected_without_allocating() {
    let raw = format!(
        "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n{:X}\r\n",
        crate::MAX_CHUNKED_BODY + 1
    );
    assert!(matches!(
        parse_request(raw.as_bytes()),
        Err(crate::ParseError::Malformed(_))
    ));
}

#[test]
fn chunked_body_survives_to_owned() {
    let owned = {
        let raw = b"POST /x HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n";
        let (req, _) = parse_request(raw).unwrap().unwrap();
        req.to_owned()
    };
    assert_eq!(owned.body, b"hi");
    assert_eq!(owned.method, "POST");
}

#[test]
fn response_serializes_directly_into_a_slice() {
    let mut resp = Response::text("hi");
    resp.header("x-test", "1");
    let mut buf = vec![0u8; resp.encoded_len()];
    let n = resp.write_to(&mut buf);
    assert_eq!(n, resp.encoded_len(), "encoded_len must match write_to");
    buf.truncate(n);
    let text = String::from_utf8(buf).unwrap();
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    assert!(text.contains("content-length: 2\r\n"), "{text}");
    assert!(text.contains("x-test: 1\r\n"), "{text}");
    assert!(text.ends_with("\r\n\r\nhi"), "{text}");
}

#[test]
fn parse_a_response_with_content_length() {
    let raw = b"HTTP/1.1 201 Created\r\nContent-Length: 4\r\n\r\npong";
    let (view, used) = parse_response(raw, false).unwrap().unwrap();
    assert_eq!(used, raw.len());
    assert_eq!(view.status, 201);
    assert_eq!(view.body, b"pong");
    let close_delimited = b"HTTP/1.1 200 OK\r\n\r\nstreamed";
    assert!(parse_response(close_delimited, false).unwrap().is_none());
    let (view, _) = parse_response(close_delimited, true).unwrap().unwrap();
    assert_eq!(view.body, b"streamed");
}

#[test]
fn parse_a_chunked_response() {
    let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
    let (view, used) = parse_response(raw, false).unwrap().unwrap();
    assert!(view.chunked, "the caller learns the body is framed");
    assert_eq!(used, raw.len());
    let mut decoder = crate::fetch::chunk::ChunkedDecoder::new();
    decoder.push(view.body);
    let (body, done) = decoder.take().unwrap();
    assert!(done, "the terminating chunk is seen");
    assert_eq!(body, b"Wikipedia");
}

#[test]
fn parse_a_chunked_response_without_content_length_or_eof() {
    let partial = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWi";
    let (view, _) = parse_response(partial, false).unwrap().unwrap();
    let mut decoder = crate::fetch::chunk::ChunkedDecoder::new();
    decoder.push(view.body);
    let (_, done) = decoder.take().unwrap();
    assert!(!done, "a short body waits for more bytes");
}

#[test]
fn url_parses_and_defaults() {
    let url = Url::parse("http://127.0.0.1:8080/a/b?q=1").unwrap();
    assert_eq!(url.scheme, "http");
    assert_eq!(url.host, "127.0.0.1");
    assert_eq!(url.port, 8080);
    assert_eq!(url.path, "/a/b");
    assert_eq!(url.query.as_deref(), Some("q=1"));
    assert_eq!(url.request_target(), "/a/b?q=1");
    assert_eq!(url.host_header(), "127.0.0.1:8080");

    let bare = Url::parse("http://localhost").unwrap();
    assert_eq!(bare.port, 80);
    assert_eq!(bare.path, "/");
    assert_eq!(bare.host_header(), "localhost");

    assert!(Url::parse("https://example.com").unwrap().scheme == "https");
    assert!(Url::parse("not-a-url").is_err());
    assert!(Url::parse("ftp://example.com").is_err());
}

#[test]
fn dns_resolves_literals_and_localhost() {
    run(async {
        let literal = crate::dns::resolve("127.0.0.1", 9)
            .await
            .expect("v4 literal");
        assert_eq!(literal, vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 9))]);

        let v6 = crate::dns::resolve("::1", 9).await.expect("v6 literal");
        assert_eq!(v6, vec![SocketAddr::from((Ipv6Addr::LOCALHOST, 9))]);

        let local = crate::dns::resolve("localhost", 80)
            .await
            .expect("localhost");
        assert_eq!(
            local.first(),
            Some(&SocketAddr::from((Ipv4Addr::LOCALHOST, 80)))
        );
        assert!(local.iter().all(|a| a.ip().is_loopback()));
    });
}

#[test]
fn sys_getaddrinfo_resolves_names_offline() {
    let local = crate::sys::resolve_host("localhost").expect("getaddrinfo localhost");
    assert!(local.iter().any(IpAddr::is_loopback), "{local:?}");

    let numeric = crate::sys::resolve_host("127.0.0.1").expect("getaddrinfo literal");
    assert!(numeric.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
}

#[test]
fn dns_injects_and_caches_a_hostname() {
    crate::dns::inject("jsrex.cache", vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))]);
    run(async {
        let first = crate::dns::resolve("jsrex.cache", 1).await.expect("first");
        assert_eq!(
            first,
            vec![SocketAddr::from((Ipv4Addr::new(10, 0, 0, 1), 1))]
        );

        crate::dns::inject("jsrex.cache", vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2))]);
        let second = crate::dns::resolve("jsrex.cache", 1).await.expect("second");
        assert_eq!(second, first, "the TTL cache serves the first result");
    });
}

#[test]
fn sse_event_wire_format() {
    let ev = ServerSentEvent::new("a\nb")
        .event("tick")
        .id("1")
        .retry(2000);
    assert_eq!(
        String::from_utf8(ev.to_wire()).unwrap(),
        "event: tick\nid: 1\nretry: 2000\ndata: a\ndata: b\n\n"
    );
    // Slice writer agrees with the Vec writer.
    let mut buf = vec![0u8; ev.encoded_len()];
    let n = ev.write_to(&mut buf);
    assert_eq!(n, ev.encoded_len());
    assert_eq!(&buf[..n], ev.to_wire().as_slice());
}
