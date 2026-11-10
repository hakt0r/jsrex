use std::io;

use rt_net_common::http::{parse_request, ParseError, Response};
use rt_net_common::ws::{accept_headers_with, upgrade_request, Upgrade};

use super::{ConnId, ConnState, Handler, Server, TickReport};

/// What handling one parsed request means for the connection's parser.
enum Outcome {
    /// Keep parsing HTTP requests from the buffer.
    Continue,
    /// The request upgraded the connection; the rest of the buffer is frames.
    Upgrade,
    /// The connection should close once its output drains.
    Close,
}

/// One parse step over a buffer.
enum Step {
    Respond {
        resp: Response,
        used: usize,
        keep_alive: bool,
        upgrade: Option<Result<Upgrade, rt_net_common::ws::WsError>>,
    },
    Partial,
    Bad(ParseError),
}

impl<H: Handler> Server<H> {
    /// Parse requests out of `bytes` in place and enqueue their responses.
    /// Returns whether the connection should close.
    pub(super) fn consume(
        &mut self,
        cid: ConnId,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<bool> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Ok(false);
        };
        let closed = if conn.ws.is_some() {
            self.feed_ws(&mut conn, bytes, report)?;
            false
        } else if conn.inbuf.is_empty() {
            self.consume_arena(&mut conn, bytes, report)?
        } else {
            self.consume_stitched(&mut conn, bytes, report)?
        };
        self.conns.insert(cid, conn);
        Ok(closed)
    }

    /// Zero-copy path: parse straight out of the arena slot.
    fn consume_arena(
        &mut self,
        conn: &mut ConnState,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<bool> {
        let mut cursor = bytes;
        while !cursor.is_empty() {
            match self.step(cursor) {
                Step::Respond {
                    resp,
                    used,
                    keep_alive,
                    upgrade,
                } => match self.handle_request(conn, resp, keep_alive, upgrade, report)? {
                    Outcome::Continue => cursor = &cursor[used..],
                    Outcome::Upgrade => {
                        let rest = &cursor[used..];
                        self.feed_ws(conn, rest, report)?;
                        return Ok(false);
                    }
                    Outcome::Close => return Ok(true),
                },
                Step::Partial => {
                    conn.inbuf.extend_from_slice(cursor);
                    break;
                }
                Step::Bad(err) => {
                    self.reject(conn, &err, report)?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Slow path: prepend the stitched prefix and parse from `inbuf`.
    fn consume_stitched(
        &mut self,
        conn: &mut ConnState,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<bool> {
        conn.inbuf.extend_from_slice(bytes);
        loop {
            match self.step(&conn.inbuf) {
                Step::Respond {
                    resp,
                    used,
                    keep_alive,
                    upgrade,
                } => {
                    conn.inbuf.drain(..used);
                    match self.handle_request(conn, resp, keep_alive, upgrade, report)? {
                        Outcome::Continue => {}
                        Outcome::Upgrade => {
                            let rest = std::mem::take(&mut conn.inbuf);
                            self.feed_ws(conn, &rest, report)?;
                            return Ok(false);
                        }
                        Outcome::Close => return Ok(true),
                    }
                }
                Step::Partial => break,
                Step::Bad(err) => {
                    conn.inbuf.clear();
                    self.reject(conn, &err, report)?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Parse one request from `buf` and run the handler. The borrow of `buf`
    /// ends when this returns the owned [`Response`].
    fn step(&mut self, buf: &[u8]) -> Step {
        match parse_request(buf) {
            Ok(Some((req, used))) => {
                let resp = self.handler.handle(&req);
                let upgrade = resp.is_websocket().then(|| upgrade_request(&req));
                Step::Respond {
                    resp,
                    used,
                    keep_alive: req.keep_alive(),
                    upgrade,
                }
            }
            Ok(None) => Step::Partial,
            Err(e) => Step::Bad(e),
        }
    }

    fn handle_request(
        &mut self,
        conn: &mut ConnState,
        resp: Response,
        keep_alive: bool,
        upgrade: Option<Result<Upgrade, rt_net_common::ws::WsError>>,
        report: &mut TickReport,
    ) -> io::Result<Outcome> {
        conn.requests += 1;
        report.requests += 1;
        if let Some(key) = upgrade {
            return self.handle_upgrade(conn, resp, key, report);
        }
        let resp_close = match self.enqueue_response(conn, &resp, report) {
            Ok(close) => close,
            Err(_) => {
                conn.close_after_flush = true;
                report.errors += 1;
                return Ok(Outcome::Close);
            }
        };
        if !keep_alive || resp_close {
            conn.close_after_flush = true;
            return Ok(Outcome::Close);
        }
        Ok(Outcome::Continue)
    }

    fn handle_upgrade(
        &mut self,
        conn: &mut ConnState,
        mut resp: Response,
        key: Result<Upgrade, rt_net_common::ws::WsError>,
        report: &mut TickReport,
    ) -> io::Result<Outcome> {
        match key {
            Ok(upgrade) => {
                accept_headers_with(&mut resp, &upgrade.key, upgrade.deflate.as_ref());
                let _ = self.enqueue_response(conn, &resp, report);
                self.begin_ws(conn, upgrade.deflate.is_some());
                Ok(Outcome::Upgrade)
            }
            Err(_) => {
                let mut bad = Response::bad_request();
                bad.header("sec-websocket-version", "13");
                let _ = self.enqueue_response(conn, &bad, report);
                conn.close_after_flush = true;
                report.errors += 1;
                Ok(Outcome::Close)
            }
        }
    }

    fn reject(
        &mut self,
        conn: &mut ConnState,
        err: &ParseError,
        report: &mut TickReport,
    ) -> io::Result<()> {
        let mut resp = Response::bad_request();
        resp.header("x-parse-error", err.to_string());
        let _ = self.enqueue_response(conn, &resp, report);
        conn.close_after_flush = true;
        report.errors += 1;
        Ok(())
    }

    pub(super) fn on_eof(&mut self, cid: ConnId, report: &mut TickReport) {
        let close_now = {
            let Some(conn) = self.conns.get_mut(&cid) else {
                return;
            };
            conn.read_closed = true;
            conn.tx_idle()
        };
        if close_now {
            self.close_conn(cid, report);
        } else if let Some(conn) = self.conns.get_mut(&cid) {
            conn.close_after_flush = true;
        }
    }
}
