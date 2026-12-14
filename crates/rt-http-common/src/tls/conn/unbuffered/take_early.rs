use super::*;

pub(crate) fn take_early(
    traffic: &mut ReadEarlyData<'_, '_, ServerConnectionData>,
) -> Result<Vec<Vec<u8>>, rustls::Error> {
    let mut chunks = Vec::new();
    while let Some(record) = traffic.next_record() {
        chunks.push(record?.payload.to_vec());
    }
    Ok(chunks)
}


pub(crate) fn encode_record(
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


pub(crate) fn encrypt_plain(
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


pub(crate) fn drain_into(buf: &mut Vec<u8>, wr: &mut dyn io::Write) -> io::Result<usize> {
    let n = wr.write(buf)?;
    buf.drain(..n);
    Ok(n)
}


pub(crate) fn encode_error(e: EncodeError) -> rustls::Error {
    rustls::Error::General(format!("rt-http: TLS encode: {e}"))
}


pub(crate) fn encrypt_error(e: EncryptError) -> rustls::Error {
    rustls::Error::General(format!("rt-http: TLS encrypt: {e}"))
}


pub(crate) fn already_kernel() -> rustls::Error {
    rustls::Error::General("rt-http: TLS connection already moved into the kernel".into())
}


pub(crate) fn failed_conn() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-http: TLS connection failed")
}


pub(crate) fn connection_failed() -> rustls::Error {
    rustls::Error::General("rt-http: TLS connection failed".into())
}


pub(crate) fn no_ciphertext() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "rt-http: kernel TLS owns the record layer",
    )
}


pub(crate) fn no_plaintext() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "rt-http: no plaintext")
}
