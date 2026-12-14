use super::*;

pub(crate) async fn read_handshake(
    reactor: &Reactor,
    fd: i32,
    deadline: Instant,
) -> io::Result<(HandshakeReply, Vec<u8>)> {
    let mut buf = Vec::new();
    loop {
        if let Some(end) = find_headers_end(&buf) {
            let head = end + 4;
            let reply = parse_handshake(&buf[..head])?;
            let leftover = buf[head..].to_vec();
            return Ok((reply, leftover));
        }
        recv_into(reactor, fd, &mut buf, deadline).await?;
    }
}


pub(crate) fn parse_handshake(head: &[u8]) -> io::Result<HandshakeReply> {
    let Some((view, _used)) = parse_response(head, true)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket handshake: incomplete head",
        ));
    };
    let mut headers = Headers::with_capacity(view.headers.len());
    for (name, value) in view.headers.iter() {
        headers.append(name.to_string(), value.to_vec());
    }
    Ok(HandshakeReply {
        status: view.status,
        headers,
    })
}


pub(crate) fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}


pub(crate) async fn recv_into(
    reactor: &Reactor,
    fd: i32,
    buf: &mut Vec<u8>,
    deadline: Instant,
) -> io::Result<()> {
    let op = reactor.submit_watched(Op::Recv { fd: FdRef::raw(fd) })?;
    let (completion, refs) = await_op_refs(reactor, op, deadline).await?;
    for r in refs {
        let arena = reactor.arena(r.arena);
        buf.extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
        reactor.release(r);
    }
    cancel_and_reap(reactor, op).await;
    if completion.result <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "websocket handshake: peer closed before replying",
        ));
    }
    Ok(())
}


pub(crate) fn to_io(err: WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}
