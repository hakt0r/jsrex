//! Moving an established connection onto the kernel record layer.
//!
//! The switch is two-phase so a connection churn (HTTP/1.1 opens one per
//! request) never drains the completion queue inline. Phase one cancels the
//! multishot recv and keeps feeding any ciphertext that was already delivered
//! to rustls; phase two, once that op's terminal CQE has arrived and rustls has
//! no buffered plaintext or pending records, extracts the keys and installs
//! them. The sequence numbers then match the wire exactly.
//!
//! After the switch the socket's `recv` returns plaintext, so RX is the same
//! multishot provided-buffer `Recv` rustls uses: the kernel decrypts into the
//! receive arena and requests are parsed there in place. TX keeps using the
//! ordinary arena-backed `Send`, plus `sendfile` for file bodies.

use std::io;
use std::sync::Arc;

use rt_ring::{FdRef, Op};

use rt_http_common::arena::SlotArena;

use super::{Conn, RxMode, RxPolicy, Server};

/// One-shot kTLS receive buffer. Big enough that the kernel packs several TLS
/// records into one completion (a plain `recv` does that; the provided-buffer
/// ring hands over one record at a time), small enough that a full pool per
/// server stays modest: `SLOT × COUNT`.
const KTLS_RX_SLOT: usize = 128 * 1024;
const KTLS_RX_COUNT: usize = 128;
/// Chunk cap for the one-shot receive pool. Four `KTLS_RX_COUNT × KTLS_RX_SLOT`
/// chunks bound it at 64 MiB; past that a connection keeps the multishot ring.
const MAX_KTLS_RX_CHUNKS: usize = 4;

/// A request body at least this big switches the connection to one-shot receive.
/// Below it the multishot ring is cheaper: the read stays armed across requests,
/// and a body that fits in one record costs a single completion either way.
const KTLS_RX_SWITCH_AT: usize = 32 * 1024;

/// A response at least this big marks an adaptive connection as kTLS-worthy.
/// Below it userspace rustls does less work per record than the TLS ULP.
pub(crate) const KTLS_SWITCH_BYTES: usize = 16 * 1024;

impl Server {
    pub(crate) fn try_activate_ktls(&mut self, conn: &mut Conn) {
        if !self.ktls || conn.ktls || !conn.ktls_ready || conn.ktls_arming || conn.tls.is_none() {
            return;
        }
        if !self.ktls_eager && !conn.ktls_wanted {
            return;
        }
        if !drained(conn) {
            self.schedule_ktls(conn);
            return;
        }
        let supported = conn
            .tls
            .as_ref()
            .and_then(|tls| tls.negotiated_cipher_suite())
            .is_some_and(rt_http_common::tls::ktls::supports);
        if !supported {
            conn.ktls_ready = false;
            return;
        }
        conn.ktls_arming = true;
        if conn.recv_armed {
            let _ = self.reactor.submit_batched(Op::Cancel {
                target: conn.recv_op,
            });
        }
        self.schedule_ktls(conn);
    }

    /// Phase two: install the keys once the cancelled recv has settled and
    /// nothing is left in rustls.
    pub(crate) fn finish_ktls_switch(&mut self, conn: &mut Conn) {
        if !conn.ktls_arming || conn.recv_armed {
            return;
        }
        if !drained(conn) {
            // The terminal CQE of the cancelled read can carry ciphertext that
            // ends mid-record. Rustls then holds a partial record and can only
            // finish it with more bytes from the socket, but the read that would
            // deliver them has already settled and is not armed. Without a read
            // the pump can never drain again, so phase two is unreachable and
            // the connection goes deaf. Leave the arming phase and re-arm: the
            // switch is retried once the pump catches up with the network.
            conn.ktls_arming = false;
            if self.rearm_ktls_recv(conn).is_err() {
                conn.close_after_flush = true;
            }
            debug_assert!(
                conn.close_after_flush
                    || conn.rx_switching
                    || conn.recv_armed
                    || self.rx_rearm.contains(&conn.id),
                "rt-http: kTLS switch needs ciphertext for connection {} but no read is armed",
                conn.id,
            );
            return;
        }
        let Some(version) = conn.tls.as_ref().and_then(|tls| tls.protocol_version()) else {
            conn.close_after_flush = true;
            return;
        };
        let Some(tls) = conn.tls.take() else {
            return;
        };
        let installed = match tls.into_kernel_secrets() {
            Ok((secrets, tls)) => {
                rt_http_common::tls::ktls::install(conn.fd, secrets, version).map(|()| tls)
            }
            Err(e) => Err(io::Error::other(format!(
                "rt-http: kernel TLS secrets: {e}"
            ))),
        };
        conn.ktls_arming = false;
        match installed {
            Ok(tls) => {
                conn.tls = Some(tls);
                conn.ktls = true;
                conn.ktls_ready = false;
                conn.plain_drained = true;
                conn.recv_armed = false;
                if self.ktls_rx_policy == RxPolicy::Always && conn.ktls_rx_slot.is_none() {
                    conn.ktls_rx_slot = self.alloc_ktls_rx();
                    if conn.ktls_rx_slot.is_some() {
                        conn.rx_mode = RxMode::OneShot;
                    }
                }
                self.ktls_switches += 1;
                if self.rearm_ktls_recv(conn).is_err() {
                    conn.close_after_flush = true;
                }
            }
            // The ULP may already be attached, so rustls can no longer own this
            // socket: closing is the only safe fallback for this connection.
            Err(_) => conn.close_after_flush = true,
        }
    }

    /// Re-arm the read a kTLS connection needs. A no-op while one is already
    /// armed. The op follows [`Conn::rx_mode`]: the multishot ring, or a plain
    /// `recv` into the connection's large slot.
    pub(crate) fn rearm_ktls_recv(&mut self, conn: &mut Conn) -> io::Result<()> {
        if conn.recv_armed || conn.rx_switching {
            return Ok(());
        }
        // A one-shot receive owns its slot until the queued ciphertext ref has
        // been consumed. Re-arming now would overwrite bytes rustls has not read
        // yet; let `flush_rx_rearm` retry once the pump drains the queue.
        let one_shot = conn.rx_mode == RxMode::OneShot && conn.ktls_rx_slot.is_some();
        if one_shot && (!conn.cipher.is_empty() || conn.cipher_off != 0) {
            if !self.rx_rearm.contains(&conn.id) {
                self.rx_rearm.push(conn.id);
            }
            return Ok(());
        }
        let op = match (conn.rx_mode, conn.ktls_rx_slot, self.ktls_rx.as_ref()) {
            (RxMode::OneShot, Some(slot), Some(arena)) => {
                let buf = arena.buf_ref(slot, 0, arena.slot_size());
                conn.rx_armed_one_shot = true;
                self.reactor.submit_batched(Op::RecvOne {
                    fd: FdRef::raw(conn.fd),
                    buf,
                })?
            }
            _ => {
                conn.rx_armed_one_shot = false;
                self.reactor.submit_batched(Op::Recv {
                    fd: FdRef::raw(conn.fd),
                })?
            }
        };
        let old = conn.recv_op;
        self.armed_recv.remove(&old);
        self.recv_index.remove(&old);
        conn.recv_op = op;
        conn.recv_armed = true;
        self.armed_recv.insert(op);
        self.recv_index.insert(op, conn.id);
        Ok(())
    }

    /// Ask for `mode` on this connection. A change while a read is armed
    /// cancels it — the socket's buffered bytes stay put, so the next arm picks
    /// them up in order — and the terminal completion flips the mode.
    pub(crate) fn request_rx_mode(&mut self, conn: &mut Conn, mode: RxMode) {
        if !conn.ktls
            || conn.rx_switching
            || conn.ktls_arming
            || conn.rx_mode == mode
            || self.ktls_rx_policy == RxPolicy::Off
        {
            return;
        }
        if mode == RxMode::OneShot {
            if conn.ktls_rx_slot.is_none() {
                conn.ktls_rx_slot = self.alloc_ktls_rx();
            }
            if conn.ktls_rx_slot.is_none() {
                return;
            }
        }
        conn.rx_want = mode;
        if !conn.recv_armed {
            conn.rx_mode = mode;
            if !self.rx_rearm.contains(&conn.id) {
                self.rx_rearm.push(conn.id);
            }
            return;
        }
        if self
            .reactor
            .submit_batched(Op::Cancel {
                target: conn.recv_op,
            })
            .is_ok()
        {
            conn.rx_switching = true;
        }
    }

    /// Ask for the mode a request body implies, from its content length. Only
    /// the adaptive policy reacts; forcing one mode ignores the body size.
    pub(crate) fn request_rx_for_body(&mut self, conn: &mut Conn, content_length: usize) {
        if content_length >= KTLS_RX_SWITCH_AT {
            conn.ktls_wanted = true;
        }
        if self.ktls_rx_policy != RxPolicy::Adaptive {
            return;
        }
        let mode = if content_length >= KTLS_RX_SWITCH_AT {
            RxMode::OneShot
        } else {
            RxMode::Multishot
        };
        self.request_rx_mode(conn, mode);
    }

    /// Finish a mode switch: the cancel's terminal completion arrived, so the
    /// connection is unarmed and the next arm uses `rx_want`.
    pub(crate) fn finish_rx_switch(&mut self, conn: &mut Conn) {
        conn.rx_switching = false;
        conn.recv_armed = false;
        conn.rx_mode = conn.rx_want;
        self.rx_switches += 1;
        if !self.rx_rearm.contains(&conn.id) {
            self.rx_rearm.push(conn.id);
        }
    }

    /// Take a slot from the one-shot receive arena, registering the arena the
    /// first time. `None` means the pool is exhausted (or its registration
    /// failed) and the connection keeps the multishot path.
    fn alloc_ktls_rx(&mut self) -> Option<u32> {
        if self.ktls_rx.is_none() {
            self.ktls_rx =
                SlotArena::new(Arc::clone(&self.reactor), KTLS_RX_SLOT, KTLS_RX_COUNT).ok();
        }
        self.ktls_rx.as_mut()?.alloc_growing(MAX_KTLS_RX_CHUNKS)
    }

    /// Return a closed connection's one-shot receive slot to the pool.
    pub(crate) fn release_ktls_rx(&mut self, conn: &mut Conn) {
        let Some(slot) = conn.ktls_rx_slot.take() else {
            return;
        };
        if let Some(arena) = self.ktls_rx.as_ref() {
            arena.free(slot);
        }
    }

    /// Re-arm every one-shot receive whose pump has consumed its slot. A
    /// connection still holding plaintext in that slot waits for the next tick:
    /// a second `recv` into the same buffer would overwrite unread bytes.
    pub(crate) fn flush_rx_rearm(&mut self, report: &mut super::TickReport) {
        if self.rx_rearm.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.rx_rearm);
        let mut retry = Vec::new();
        for cid in pending {
            let ready = match self.conns.get(&cid) {
                Some(c) if c.rx_mode == RxMode::OneShot => {
                    !c.read_closed && c.cipher.is_empty() && c.cipher_off == 0
                }
                Some(c) => !c.read_closed && !c.rx_switching,
                None => continue,
            };
            if !ready {
                if let Some(conn) = self.conns.get_mut(&cid) {
                    if !conn.needs_pump {
                        conn.needs_pump = true;
                    }
                }
                if !self.repump.contains(&cid) {
                    self.repump.push(cid);
                }
                retry.push(cid);
                continue;
            }
            let Some(mut conn) = self.conns.remove(&cid) else {
                continue;
            };
            let result = self.rearm_ktls_recv(&mut conn);
            self.conns.insert(cid, conn);
            if result.is_err() {
                self.fail_conn(cid, report);
            }
        }
        for cid in retry {
            if !self.rx_rearm.contains(&cid) {
                self.rx_rearm.push(cid);
            }
        }
    }

    /// Connections moved onto the kernel record layer since startup.
    pub fn kernel_tls_switches(&self) -> u64 {
        self.ktls_switches
    }

    /// Receive-mode switches (multishot ring ⇄ one-shot large buffer), for tests.
    pub fn kernel_tls_rx_switches(&self) -> u64 {
        self.rx_switches
    }

    fn schedule_ktls(&mut self, conn: &Conn) {
        if !self.repump.contains(&conn.id) {
            self.repump.push(conn.id);
        }
    }
}

pub(crate) fn drained(conn: &Conn) -> bool {
    conn.inflight.is_none()
        && conn.tx_len == 0
        && conn.pending_out() == 0
        && conn.cipher.is_empty()
        && conn.cipher_off == 0
        && conn.plain_drained
        && conn.tls.as_ref().is_some_and(|tls| tls.ready_for_kernel())
}
