use super::*;

pub(crate) fn take<'a>(data: &'a [u8], at: &mut usize, len: usize) -> io::Result<&'a [u8]> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| invalid("bundle offset overflow"))?;
    let slice = data
        .get(*at..end)
        .ok_or_else(|| invalid("truncated bundle"))?;
    *at = end;
    Ok(slice)
}


pub(crate) fn take_u32(data: &[u8], at: &mut usize) -> io::Result<u32> {
    let bytes = take(data, at, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().map_err(|_| invalid("bad u32"))?,
    ))
}


pub(crate) fn take_str(data: &[u8], at: &mut usize) -> io::Result<String> {
    let len = take_u32(data, at)? as usize;
    let bytes = take(data, at, len)?;
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("bundle path is not UTF-8"))
}


pub(crate) fn take_opt(data: &[u8], at: &mut usize) -> io::Result<Option<String>> {
    let flag = take(data, at, 1)?[0];
    match flag {
        0 => Ok(None),
        1 => take_str(data, at).map(Some),
        _ => Err(invalid("bad optional field")),
    }
}


pub(crate) fn leak(entries: Vec<Entry>) -> &'static [(&'static str, &'static [u8])] {
    let table: Vec<(&'static str, &'static [u8])> = entries
        .into_iter()
        .map(|entry| {
            let path: &'static str = Box::leak(entry.path.into_boxed_str());
            let bytes: &'static [u8] = Box::leak(entry.bytes.into_boxed_slice());
            (path, bytes)
        })
        .collect();
    Box::leak(table.into_boxed_slice())
}


pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
