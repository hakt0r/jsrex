use std::collections::VecDeque;
use std::io;

use rustls::kernel::KernelConnection;
use rustls::server::{ServerConnectionData, UnbufferedServerConnection};
use rustls::unbuffered::{
    ConnectionState, EncodeError, EncodeTlsData, EncryptError, ReadEarlyData, ReadTraffic,
    UnbufferedStatus, WriteTraffic,
};
use rustls::{ConnectionTrafficSecrets, ExtractedSecrets, ProtocolVersion, SupportedCipherSuite};

use super::DEFAULT_BUFFER_LIMIT;
use crate::tls::ServerConfig;

const READ_CHUNK: usize = 16 * 1024;
const ENCODE_CHUNK: usize = 16 * 1024;
const MAX_FRAGMENT: usize = 16 * 1024;
const RECORD_OVERHEAD: usize = 32;

enum State {
    Handshaking(UnbufferedServerConnection),
    Kernel(KernelConnection<ServerConnectionData>),
}

/// A server connection on the unbuffered rustls state machine, adapted back to
/// the byte-stream shape the pump and transmitter drive. The kTLS switch turns
/// its handshaking state into a [`KernelConnection`], after which this type is a
/// plaintext passthrough plus the handle rustls needs for key updates.
pub struct Unbuffered {
    state: State,
    /// rustls queued a fatal alert (and may have called `send_fatal_alert` once).
    /// Re-feeding the offending record would make rustls send a second alert,
    /// which it asserts against; after this latches, only the alert is flushed.
    failed: bool,
    incoming: Vec<u8>,
    plaintext: VecDeque<Vec<u8>>,
    outgoing: Vec<u8>,
    plain: Vec<u8>,
    /// Persistent read target: a fresh stack buffer would be zeroed on every
    /// `read_tls`, which is pure waste on the per-request path.
    scratch: Vec<u8>,
}

impl Unbuffered {
    pub fn new(config: ServerConfig) -> io::Result<Self> {
        let conn = UnbufferedServerConnection::new(config).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt-http: server TLS: {e}"),
            )
        })?;
        Ok(Self {
            state: State::Handshaking(conn),
            failed: false,
            incoming: Vec::new(),
            plaintext: VecDeque::new(),
            outgoing: Vec::new(),
            plain: Vec::new(),
            scratch: vec![0u8; READ_CHUNK],
        })
    }

    /// Whether rustls raised a fatal error on this connection. The server reacts
    /// to this by closing the connection; feeding more records can only re-send
    /// an alert rustls already sent (`send_fatal_alert` asserts it has not).
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    pub fn read_tls(&mut self, rd: &mut dyn io::Read) -> io::Result<usize> {
        if self.failed {
            return Err(failed_conn());
        }
        if matches!(self.state, State::Kernel(_)) {
            return Err(no_ciphertext());
        }
        let mut chunk = &mut self.scratch[..];
        let n = rd.read(&mut chunk)?;
        self.incoming.extend_from_slice(&chunk[..n]);
        Ok(n)
    }

    pub fn process_new_packets(&mut self) -> Result<(), rustls::Error> {
        self.drive()
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if matches!(self.state, State::Kernel(_)) {
            return Err(no_plaintext());
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let Some(front) = self.plaintext.front_mut() else {
            return Err(no_plaintext());
        };
        let n = buf.len().min(front.len());
        buf[..n].copy_from_slice(&front[..n]);
        front.drain(..n);
        if front.is_empty() {
            self.plaintext.pop_front();
        }
        Ok(n)
    }

    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.failed {
            return Err(failed_conn());
        }
        let room = DEFAULT_BUFFER_LIMIT.saturating_sub(self.plain.len());
        let n = buf.len().min(room);
        self.plain.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    pub fn write_tls(&mut self, wr: &mut dyn io::Write) -> io::Result<usize> {
        if matches!(self.state, State::Kernel(_)) {
            return drain_into(&mut self.plain, wr);
        }
        let driven = self.drive();
        let n = drain_into(&mut self.outgoing, wr)?;
        driven.map_err(io::Error::other)?;
        Ok(n)
    }

    pub fn is_handshaking(&self) -> bool {
        match &self.state {
            State::Handshaking(conn) => conn.is_handshaking(),
            State::Kernel(_) => false,
        }
    }

    pub fn wants_write(&self) -> bool {
        match &self.state {
            State::Handshaking(conn) => {
                !self.outgoing.is_empty() || !self.plain.is_empty() || conn.wants_write()
            }
            State::Kernel(_) => !self.plain.is_empty(),
        }
    }

    /// True when rustls holds no bytes that the kernel cannot take over: no
    /// handshake in flight, no encoded output, no plaintext, and no partial
    /// ciphertext record buffered above the socket.
    pub fn ready_for_kernel(&self) -> bool {
        match &self.state {
            State::Handshaking(conn) => {
                !self.failed
                    && !conn.is_handshaking()
                    && self.incoming.is_empty()
                    && self.plaintext.is_empty()
                    && !self.wants_write()
            }
            State::Kernel(_) => false,
        }
    }

    pub fn peer_certificates(&self) -> Option<Vec<Vec<u8>>> {
        let conn = match &self.state {
            State::Handshaking(conn) => conn,
            State::Kernel(_) => return None,
        };
        conn.peer_certificates()
            .map(|certs| certs.iter().map(|der| der.as_ref().to_vec()).collect())
    }

    pub fn alpn_protocol(&self) -> Option<Vec<u8>> {
        match &self.state {
            State::Handshaking(conn) => conn.alpn_protocol().map(|p| p.to_vec()),
            State::Kernel(_) => None,
        }
    }

    pub fn protocol_version(&self) -> Option<ProtocolVersion> {
        match &self.state {
            State::Handshaking(conn) => conn.protocol_version(),
            State::Kernel(conn) => Some(conn.protocol_version()),
        }
    }

    pub fn negotiated_cipher_suite(&self) -> Option<SupportedCipherSuite> {
        match &self.state {
            State::Handshaking(conn) => conn.negotiated_cipher_suite(),
            State::Kernel(conn) => Some(conn.negotiated_cipher_suite()),
        }
    }

    pub fn into_kernel(self) -> Result<(ExtractedSecrets, Self), rustls::Error> {
        if self.failed {
            return Err(connection_failed());
        }
        let Self {
            state,
            failed,
            incoming,
            plaintext,
            outgoing,
            plain,
            scratch,
        } = self;
        let State::Handshaking(conn) = state else {
            return Err(already_kernel());
        };
        let (secrets, kernel) = conn.dangerous_into_kernel_connection()?;
        let conn = Self {
            state: State::Kernel(kernel),
            failed,
            incoming,
            plaintext,
            outgoing,
            plain,
            scratch,
        };
        Ok((secrets, conn))
    }

    pub fn update_tx_secret(
        &mut self,
    ) -> Result<(u64, ConnectionTrafficSecrets), rustls::Error> {
        self.kernel()?.update_tx_secret()
    }

    pub fn update_rx_secret(
        &mut self,
    ) -> Result<(u64, ConnectionTrafficSecrets), rustls::Error> {
        self.kernel()?.update_rx_secret()
    }

    fn kernel(&mut self) -> Result<&mut KernelConnection<ServerConnectionData>, rustls::Error> {
        match &mut self.state {
            State::Kernel(conn) => Ok(conn),
            State::Handshaking(_) => Err(already_kernel()),
        }
    }

    fn drive(&mut self) -> Result<(), rustls::Error> {
        if self.failed {
            return Ok(());
        }
        loop {
            let (discard, step) = self.step();
            let stop = step.stop;
            if let Some(error) = self.apply(discard, step) {
                self.failed = true;
                self.plain.clear();
                self.flush_alert();
                self.incoming.clear();
                return Err(error);
            }
            if stop {
                return Ok(());
            }
        }
    }

    /// Encode whatever rustls already holds (the fatal alert) without touching
    /// the record stream again: while `sendable_tls` is non-empty,
    /// `process_tls_records` returns it before the deframer runs.
    fn flush_alert(&mut self) {
        while self.rustls_wants_write() {
            let (discard, step) = self.step();
            let encoded = !step.encoded.is_empty();
            let _ = self.apply(discard, step);
            if !encoded {
                return;
            }
        }
    }

    fn rustls_wants_write(&mut self) -> bool {
        match &mut self.state {
            State::Handshaking(conn) => conn.wants_write(),
            State::Kernel(_) => false,
        }
    }

    /// Applies the status's `discard` and output, then reports any error.
    fn apply(&mut self, discard: usize, step: Step) -> Option<rustls::Error> {
        let Step {
            plaintext,
            encoded,
            error,
            ..
        } = step;
        self.incoming.drain(..discard.min(self.incoming.len()));
        self.outgoing.extend_from_slice(&encoded);
        self.plaintext.extend(plaintext);
        error
    }

    fn step(&mut self) -> (usize, Step) {
        let State::Handshaking(conn) = &mut self.state else {
            return (0, Step::from_error(already_kernel()));
        };
        let UnbufferedStatus { discard, state } = conn.process_tls_records(&mut self.incoming);
        let mut step = Step::default();
        match state {
            Ok(ConnectionState::ReadTraffic(mut traffic)) => {
                step.plaintext = assign(take_records(&mut traffic), &mut step.error);
            }
            Ok(ConnectionState::ReadEarlyData(mut traffic)) => {
                step.plaintext = assign(take_early(&mut traffic), &mut step.error);
            }
            Ok(ConnectionState::EncodeTlsData(mut encode)) => {
                step.encoded = assign(encode_record(&mut encode), &mut step.error);
            }
            Ok(ConnectionState::TransmitTlsData(data)) => data.done(),
            Ok(ConnectionState::WriteTraffic(mut traffic)) => {
                let plain = std::mem::take(&mut self.plain);
                if let Err(e) = encrypt_plain(&mut traffic, &plain, &mut self.outgoing) {
                    step.error = Some(e);
                }
                step.stop = true;
            }
            Ok(ConnectionState::BlockedHandshake)
            | Ok(ConnectionState::PeerClosed)
            | Ok(ConnectionState::Closed) => step.stop = true,
            Ok(_) => step.stop = true,
            Err(e) => step.error = Some(e),
        }
        (discard, step)
    }
}

#[derive(Default)]
struct Step {
    plaintext: Vec<Vec<u8>>,
    encoded: Vec<u8>,
    stop: bool,
    error: Option<rustls::Error>,
}

impl Step {
    fn from_error(error: rustls::Error) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

fn assign<T>(result: Result<T, rustls::Error>, error: &mut Option<rustls::Error>) -> T
where
    T: Default,
{
    match result {
        Ok(value) => value,
        Err(e) => {
            *error = Some(e);
            T::default()
        }
    }
}

fn take_records(
    traffic: &mut ReadTraffic<'_, '_, ServerConnectionData>,
) -> Result<Vec<Vec<u8>>, rustls::Error> {
    let mut chunks = Vec::new();
    while let Some(record) = traffic.next_record() {
        chunks.push(record?.payload.to_vec());
    }
    Ok(chunks)
}

fn take_early(
    traffic: &mut ReadEarlyData<'_, '_, ServerConnectionData>,
) -> Result<Vec<Vec<u8>>, rustls::Error> {
    let mut chunks = Vec::new();
    while let Some(record) = traffic.next_record() {
        chunks.push(record?.payload.to_vec());
    }
    Ok(chunks)
}

fn encode_record(
    encode: &mut EncodeTlsData<'_, ServerConnectionData>,
) -> Result<Vec<u8>, rustls::Error> {
    let mut buf = vec![0u8; ENCODE_CHUNK];
    match encode.encode(&mut buf) {
        Ok(n) => Ok(buf[..n].to_vec()),
        Err(EncodeError::InsufficientSize(size)) => {
            let mut buf = vec![0u8; size.required_size];
            let n = encode.encode(&mut buf).map_err(encode_error)?;
            Ok(buf[..n].to_vec())
        }
        Err(e) => Err(encode_error(e)),
    }
}

fn encrypt_plain(
    traffic: &mut WriteTraffic<'_, ServerConnectionData>,
    plain: &[u8],
    outgoing: &mut Vec<u8>,
) -> Result<(), rustls::Error> {
    if plain.is_empty() {
        return Ok(());
    }
    let start = outgoing.len();
    let fragments = plain.len().div_ceil(MAX_FRAGMENT);
    let mut room = plain.len() + fragments * RECORD_OVERHEAD;
    loop {
        outgoing.resize(start + room, 0);
        match traffic.encrypt(plain, &mut outgoing[start..]) {
            Ok(n) => {
                outgoing.truncate(start + n);
                return Ok(());
            }
            Err(EncryptError::InsufficientSize(size)) => {
                outgoing.truncate(start);
                room = size.required_size;
            }
            Err(e) => {
                outgoing.truncate(start);
                return Err(encrypt_error(e));
            }
        }
    }
}

fn drain_into(buf: &mut Vec<u8>, wr: &mut dyn io::Write) -> io::Result<usize> {
    let n = wr.write(buf)?;
    buf.drain(..n);
    Ok(n)
}

fn encode_error(e: EncodeError) -> rustls::Error {
    rustls::Error::General(format!("rt-http: TLS encode: {e}"))
}

fn encrypt_error(e: EncryptError) -> rustls::Error {
    rustls::Error::General(format!("rt-http: TLS encrypt: {e}"))
}

fn already_kernel() -> rustls::Error {
    rustls::Error::General("rt-http: TLS connection already moved into the kernel".into())
}

fn failed_conn() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-http: TLS connection failed")
}

fn connection_failed() -> rustls::Error {
    rustls::Error::General("rt-http: TLS connection failed".into())
}

fn no_ciphertext() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "rt-http: kernel TLS owns the record layer",
    )
}

fn no_plaintext() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "rt-http: no plaintext")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> crate::tls::ServerConfig {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate cert");
        crate::tls::server_config(
            certified.cert.pem().as_bytes(),
            certified.signing_key.serialize_pem().as_bytes(),
        )
        .expect("server config")
    }

    fn garbage_record() -> Vec<u8> {
        vec![0x63, 0x03, 0x03, 0x00, 0x01, 0x00]
    }

    #[test]
    fn a_fatal_record_is_not_processed_twice() {
        let mut conn = Unbuffered::new(config()).expect("connection");
        conn.read_tls(&mut &garbage_record()[..]).expect("read");

        let error = conn.process_new_packets();
        assert!(error.is_err(), "the garbage record must fail the handshake");
        assert!(conn.is_failed(), "the driver latches the failure");

        let mut wire = Vec::new();
        conn.write_tls(&mut wire).expect("flush the fatal alert");
        let alert_len = wire.len();
        assert!(alert_len > 0, "the first fatal alert must still be emitted");

        assert!(
            conn.process_new_packets().is_ok(),
            "a failed driver never touches the record stream again"
        );
        conn.write_tls(&mut wire)
            .expect("a second flush is harmless");
        assert_eq!(wire.len(), alert_len, "the fatal alert is emitted once");
        assert!(
            !conn.wants_write(),
            "nothing is left queued after the alert"
        );

        assert!(
            conn.read_tls(&mut &garbage_record()[..]).is_err(),
            "ciphertext is refused once the record layer is dead"
        );
        assert!(
            conn.write(b"late plaintext").is_err(),
            "plaintext is refused once the record layer is dead"
        );
        assert!(
            !conn.ready_for_kernel(),
            "a failed conn never moves to kTLS"
        );
        assert!(conn.into_kernel().is_err(), "nor gives up its secrets");
    }
}
