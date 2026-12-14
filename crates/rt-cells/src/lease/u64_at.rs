use super::*;

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> io::Result<u64> {
    let end = at
        .checked_add(8)
        .ok_or_else(|| invalid_record("lease record offset overflow"))?;
    let chunk = bytes
        .get(at..end)
        .ok_or_else(|| invalid_record("truncated lease record"))?;
    let array = <[u8; 8]>::try_from(chunk).map_err(|_| invalid_record("truncated lease record"))?;
    Ok(u64::from_le_bytes(array))
}


pub(crate) fn u32_at(bytes: &[u8], at: usize) -> io::Result<u32> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| invalid_record("lease record offset overflow"))?;
    let chunk = bytes
        .get(at..end)
        .ok_or_else(|| invalid_record("truncated lease record"))?;
    let array = <[u8; 4]>::try_from(chunk).map_err(|_| invalid_record("truncated lease record"))?;
    Ok(u32::from_le_bytes(array))
}


pub(crate) fn millis_since_epoch(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}


pub(crate) fn millis_u64(duration: Duration) -> io::Result<u64> {
    u64::try_from(duration.as_millis()).map_err(|_| invalid_record("lease ttl too large"))
}


pub(crate) fn held() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "rt-cells: cell already has a live lease",
    )
}


pub(crate) fn no_lease() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "rt-cells: cell has no live lease",
    )
}


pub(crate) fn stale() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "rt-cells: stale lease owner or epoch",
    )
}


pub(crate) fn stale_record() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "rt-cells: stale lease record")
}


pub(crate) fn overflow() -> io::Error {
    io::Error::other("rt-cells: lease deadline overflow")
}


pub(crate) fn invalid_record(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}


pub(crate) fn invalid_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("rt-cells: {message}"))
}
