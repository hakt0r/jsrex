use std::io;
use std::time::{Duration, Instant};

use rt_net::{FetchedBody, FetchedResponse};

use rt_http_common::arena::SlotArena;
use rt_http_common::tls::CipherIn;

use super::tls_client::TlsClient;
use super::wire::parse_slot;

impl TlsClient {
    /// Feed queued ciphertext to rustls. Returns whether any bytes were consumed.
    pub(crate) fn feed(&mut self) -> io::Result<bool> {
        if self.cipher.is_empty() {
            return Ok(false);
        }
        let mut progressed = false;
        let reactor = self.owner.reactor()?;
        loop {
            let mut input = CipherIn::new(
                &reactor,
                rt_http_common::arena::ArenaBases::none(),
                std::mem::take(&mut self.cipher),
                self.cipher_off,
            );
            let read = self.tls.read_tls(&mut input);
            self.cipher = input.queue;
            self.cipher_off = input.off;
            match read {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(_) => {
                    progressed = true;
                    self.tls.process_new_packets().map_err(|e| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("rt-http fetch: TLS: {e}"),
                        )
                    })?;
                }
                // rustls reports a full received-plaintext buffer as `Other`.
                // That is backpressure, not a failure: leave the ciphertext
                // queued and let the caller drain plaintext before resuming.
                // (The server pump mirrors this in `feed_tls`.)
                Err(ref e) if e.kind() == io::ErrorKind::Other => break,
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(progressed)
    }

    /// Read decrypted plaintext into `out`, waiting on the ring as needed.
    pub(crate) async fn read_some(
        &mut self,
        out: &mut [u8],
        deadline: Instant,
    ) -> io::Result<usize> {
        let reactor = self.owner.reactor()?;
        loop {
            match self.tls.read(out) {
                Ok(n) => return Ok(n),
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
            // Only loop on real progress: a partial TLS record stays in the
            // queue until the rest arrives, and re-feeding it makes no progress.
            if self.feed()? {
                continue;
            }
            let progressed = self.collect_recv();
            if progressed && !self.cipher.is_empty() {
                continue;
            }
            if self.eof {
                return Ok(0);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "rt-http fetch: response timed out",
                ));
            }
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            reactor
                .wait_watched(&[self.owner.recv_op], remaining)
                .await?;
        }
    }

    /// Read the response, preferring the zero-copy single-slot path.
    pub(crate) async fn recv_response(
        &mut self,
        deadline: Instant,
        plain: &SlotArena,
        rx_slot: u32,
    ) -> io::Result<FetchedResponse> {
        let mut staged: Option<Vec<u8>> = None;
        loop {
            let read = {
                let buf = plain.slot_mut(rx_slot);
                self.read_some(buf, deadline).await?
            };

            if read > 0 {
                let slot_bytes = &plain.slot_mut(rx_slot)[..read];
                if let Some(buf) = staged.as_mut() {
                    buf.extend_from_slice(slot_bytes);
                } else {
                    match parse_slot(slot_bytes, self.eof) {
                        Ok(Some((head, within, blen))) => {
                            let body = if blen == 0 {
                                FetchedBody::Owned(Vec::new())
                            } else {
                                FetchedBody::Arena(vec![plain.buf_ref(
                                    rx_slot,
                                    within as usize,
                                    blen as usize,
                                )])
                            };
                            return Ok(head.into_response(body));
                        }
                        Ok(None) => {
                            staged = Some(slot_bytes.to_vec());
                        }
                        Err(e) => {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string()));
                        }
                    }
                }
            }

            if let Some(buf) = staged.as_ref() {
                match parse_slot(buf, self.eof) {
                    Ok(Some((head, within, blen))) => {
                        let body = FetchedBody::Owned(
                            buf[within as usize..(within + blen) as usize].to_vec(),
                        );
                        return Ok(head.into_response(body));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string()));
                    }
                }
            }

            if self.eof {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "rt-http fetch: connection closed before a complete response",
                ));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "rt-http fetch: response timed out",
                ));
            }
        }
    }
}
