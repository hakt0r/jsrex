use std::io;
use std::sync::Arc;

use rt_http_common::http2::{Body, H2Server, ALPN_H2, H2_PREFACE};
use rt_http_common::tls::CipherIn;

use super::tx::write_plaintext;
use super::types::{BodyLease, BodySource, StagedRequest};
use super::{Alpn, Conn, ConnId, H2State, Server, TickReport};

/// The most plaintext slots one tick drains for one HTTP/1.1 connection. A
/// buffered upload is consumed in one pass instead of one slot per idle tick.
const PLAINTEXT_BURST: usize = 64;

impl Server {
    pub(crate) fn pump(&mut self, cid: ConnId, report: &mut TickReport) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Ok(());
        };
        let result = self.pump_inner(&mut conn, report);
        self.finish_ktls_switch(&mut conn);
        self.try_activate_ktls(&mut conn);
        self.conns.insert(cid, conn);
        result
    }

    fn pump_inner(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<()> {
        conn.needs_pump = false;
        if conn.tls.as_ref().is_some_and(|tls| tls.is_handshaking()) && !conn.cipher.is_empty() {
            if self.handshake_budget == 0 {
                if conn.dirty {
                    self.mark_output(conn);
                }
                self.mark_repump(conn);
                return Ok(());
            }
            self.handshake_budget -= 1;
        }
        if conn.tls.is_some() && !conn.ktls {
            if !self.feed_tls(conn, report)? {
                if conn.dirty {
                    self.mark_output(conn);
                }
                return Ok(());
            }
            if conn.alpn.is_none() {
                choose_alpn(conn);
                if conn.h2.is_some() {
                    self.h2_active = true;
                }
            }
            // A finished handshake can still owe post-handshake records (the
            // session ticket, a client-certificate request, close_notify).
            // Write them now: a client that hands the keys to the kernel needs
            // the record boundary, and `ready_for_kernel` stays false until
            // rustls has nothing queued, so an unflushed ticket pins the whole
            // connection on the userspace record layer.
            if conn.tls.as_ref().is_some_and(|tls| tls.wants_write()) {
                conn.dirty = true;
                self.mark_output(conn);
            }
        } else if conn.alpn.is_none() && !self.sniff_preface(conn)? {
            return Ok(());
        }

        if conn.tunnel.is_some() {
            let result = self.pump_tunnel(conn);
            if conn.dirty {
                self.mark_output(conn);
            }
            return result;
        }
        if conn.alpn == Some(Alpn::H2) {
            let result = self.pump_h2(conn, report);
            if conn.dirty {
                self.mark_output(conn);
            }
            return result;
        }
        let result = self.pump_h1(conn, report);
        if conn.dirty {
            self.mark_output(conn);
        }
        result
    }

    /// Feed ciphertext to rustls and decrypt whatever becomes complete. Returns
    /// `false` while the handshake is still in progress (nothing to parse yet).
    fn feed_tls(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<bool> {
        if conn.tls.as_ref().is_some_and(|tls| tls.is_failed()) {
            return Ok(false);
        }
        if conn.cipher.is_empty() {
            return Ok(!conn.tls.as_ref().is_some_and(|tls| tls.is_handshaking()));
        }
        let reactor = &self.reactor;
        let mut eof = false;
        loop {
            if conn.cipher.is_empty() {
                break;
            }
            let mut input = CipherIn::new(
                reactor,
                self.arena_bases(),
                std::mem::take(&mut conn.cipher),
                conn.cipher_off,
            );
            let read = match conn.tls.as_mut() {
                Some(tls) => tls.read_tls(&mut input),
                None => Ok(0),
            };
            conn.cipher = input.queue;
            conn.cipher_off = input.off;
            match read {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(_) => {
                    if !decrypt(conn) {
                        conn.dirty = true;
                        conn.close_after_flush = true;
                        report.errors += 1;
                        return Ok(false);
                    }
                    conn.plain_drained = false;
                    conn.dirty = true;
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                // rustls signals backpressure (its fixed 16 KiB received-plaintext
                // buffer is full) as `ErrorKind::Other`. Leave the rest queued;
                // the next tick's `pump_h2` drains plaintext and reading resumes.
                Err(ref e) if e.kind() == io::ErrorKind::Other => {
                    self.mark_repump(conn);
                    break;
                }
                Err(_) => {
                    conn.dirty = true;
                    conn.close_after_flush = true;
                    report.errors += 1;
                    return Ok(false);
                }
            }
        }
        if eof {
            conn.read_closed = true;
        }
        if !conn.cipher.is_empty() {
            self.mark_repump(conn);
        }
        let handshaking = conn
            .tls
            .as_ref()
            .map(|tls| tls.is_handshaking())
            .unwrap_or(false);
        if !handshaking {
            conn.ktls_ready = self.ktls;
        }
        Ok(!handshaking)
    }

    /// Read a cleartext connection's first bytes and classify it: the HTTP/2
    /// connection preface switches it to h2c, anything else stays HTTP/1.1.
    /// Returns `false` while the sample is still a prefix of the preface.
    fn sniff_preface(&mut self, conn: &mut Conn) -> io::Result<bool> {
        let mut buf = [0u8; H2_PREFACE.len()];
        loop {
            let want = H2_PREFACE.len() - conn.preface.len();
            if want == 0 {
                break;
            }
            let n = self.read_plain(conn, &mut buf[..want])?;
            if n == 0 {
                break;
            }
            conn.preface.extend_from_slice(&buf[..n]);
        }
        match classify(&conn.preface) {
            None => Ok(false),
            Some(Alpn::H2) => {
                begin_h2(conn, false);
                self.h2_active = true;
                let _ = std::mem::take(&mut conn.preface);
                conn.alpn = Some(Alpn::H2);
                Ok(true)
            }
            Some(Alpn::Http1) => {
                let bytes = std::mem::take(&mut conn.preface);
                conn.inbuf.extend_from_slice(&bytes);
                conn.alpn = Some(Alpn::Http1);
                Ok(true)
            }
        }
    }

    /// Read whatever plaintext the transport currently holds into `out`
    /// (rustls's decrypted buffer on TLS, the receive refs on cleartext).
    pub(crate) fn read_plain(&self, conn: &mut Conn, out: &mut [u8]) -> io::Result<usize> {
        if conn.ktls {
            return self.read_plain_refs(conn, out);
        }
        let Some(tls) = conn.tls.as_mut() else {
            return self.read_plain_refs(conn, out);
        };
        let mut total = 0usize;
        let read = loop {
            if total == out.len() {
                break Ok(total);
            }
            match tls.read(&mut out[total..]) {
                Ok(0) => break Ok(total),
                Ok(n) => total += n,
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break Ok(total),
                Err(e) => break Err(e),
            }
        };
        if let Ok(n) = read {
            conn.plain_drained = n < out.len();
        }
        read
    }

    fn read_plain_refs(&self, conn: &mut Conn, out: &mut [u8]) -> io::Result<usize> {
        let Some(front) = conn.cipher.front().copied() else {
            return Ok(0);
        };
        let base = self
            .arena_bases()
            .base_of(front.arena)
            .unwrap_or_else(|| self.reactor.arena_ptr(front.arena) as usize);
        if base == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-http: unknown plaintext arena",
            ));
        }
        let start = front.offset as usize + conn.cipher_off;
        let end = front.offset as usize + front.len as usize;
        let n = (end - start).min(out.len());
        // SAFETY: the arena lives until the reactor drops, and `start + n` is
        // inside the `BufRef` the kernel delivered.
        let bytes = unsafe { std::slice::from_raw_parts((base as *const u8).add(start), n) };
        out[..n].copy_from_slice(bytes);
        conn.cipher_off += n;
        if conn.cipher_off >= front.len as usize {
            conn.cipher.pop_front();
            self.reactor.release(front);
            conn.cipher_off = 0;
        }
        Ok(n)
    }

    fn pump_h1(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<()> {
        if conn.ktls {
            return self.pump_h1_ktls(conn, report);
        }
        for _ in 0..PLAINTEXT_BURST {
            if self.request_stream_paused(conn) {
                self.mark_repump(conn);
                return Ok(());
            }
            if conn.tls.is_some() && !conn.cipher.is_empty() && !self.feed_tls(conn, report)? {
                return Ok(());
            }
            let slot = conn.rx_slot;
            let read = {
                let buf = self.plain.slot_mut(slot);
                self.read_plain(conn, buf)?
            };
            if read == 0 {
                return Ok(());
            }
            let arena = self.plain.id();
            let base = slot as usize * self.plain.slot_size();
            if conn.ws.is_some() {
                self.consume_ws(conn, arena, base, read);
            } else {
                self.consume_plaintext(conn, arena, base, read, report)?;
            }
            if conn.head_pinned {
                conn.head_pinned = false;
                self.mark_repump(conn);
                return Ok(());
            }
            if read < self.plain.slot_size() && conn.cipher.is_empty() && conn.plain_drained {
                return Ok(());
            }
        }
        self.mark_repump(conn);
        Ok(())
    }

    /// kTLS plaintext arrives as provided-buffer refs the kernel decrypted in
    /// place, so requests are parsed straight out of the receive arena: no copy
    /// into a slot, and a staged head/body can alias the arena bytes.
    fn pump_h1_ktls(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<()> {
        for _ in 0..PLAINTEXT_BURST {
            if self.request_stream_paused(conn) {
                self.mark_repump(conn);
                return Ok(());
            }
            let Some(front) = conn.cipher.front().copied() else {
                return Ok(());
            };
            let base = front.offset as usize + conn.cipher_off;
            let len = front.offset as usize + front.len as usize - base;
            if conn.ws.is_some() {
                self.consume_ws(conn, front.arena, base, len);
            } else {
                self.consume_plaintext(conn, front.arena, base, len, report)?;
            }
            if conn.head_pinned {
                conn.head_pinned = false;
                self.mark_repump(conn);
                return Ok(());
            }
            conn.cipher.pop_front();
            conn.cipher_off = 0;
            self.reactor.release(front);
        }
        self.mark_repump(conn);
        Ok(())
    }



}

mod pump_h2;
pub(crate) use pump_h2::*;
