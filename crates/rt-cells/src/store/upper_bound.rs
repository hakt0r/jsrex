use super::*;

pub(crate) fn upper_bound(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut end = prefix.to_vec();
    loop {
        match end.pop()? {
            0xFF => continue,
            byte => {
                end.push(byte + 1);
                return Some(end);
            }
        }
    }
}


pub(crate) fn read_u64<T: ReadableTable<&'static str, &'static [u8]>>(
    table: &T,
    key: &str,
) -> io::Result<u64> {
    let entry = table.get(key).map_err(|error| failed("read meta", error))?;
    let Some(guard) = entry else {
        return Ok(0);
    };
    match <[u8; 8]>::try_from(guard.value()) {
        Ok(bytes) => Ok(u64::from_le_bytes(bytes)),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("rt-cells: corrupt meta value for {key}"),
        )),
    }
}


pub(crate) fn write_u64(table: &mut MetaTable<'_>, key: &str, value: u64) -> io::Result<()> {
    let bytes = value.to_le_bytes();
    table
        .insert(key, bytes.as_slice())
        .map(|_| ())
        .map_err(|error| failed("write meta", error))
}


pub(crate) fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: {what} failed: {error}"),
    )
}


pub(crate) fn open_error(error: DatabaseError) -> io::Error {
    match error {
        DatabaseError::DatabaseAlreadyOpen => io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-cells: cell database is locked by another owner",
        ),
        error => failed("open", error),
    }
}


pub(crate) fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-cells: cell has been evicted")
}
