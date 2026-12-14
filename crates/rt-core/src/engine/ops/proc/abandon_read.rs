use super::*;

/// Abandon a timed-out child read: cancel it, let the central drain park its
/// terminal completion, and release the buffer ref so the pipe slot is not
/// orphaned under the next read.
pub(crate) async fn abandon_read<F>(reactor: &rt_ring::Reactor, stash: &Stash, op: rt_ring::OpId, mut drain: F)
where
    F: FnMut(),
{
    let _ = reactor.submit(Op::Cancel { target: op });
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        drain();
        if stash.take(op).is_some() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        let _ = reactor.wait(Duration::from_millis(5)).await;
    }
    release_refs(reactor, op);
    // A completion can land after the settle loop; releasing by op returns any
    // ref it routed to the ready queue, which would otherwise pin its slot.
    reactor.unwatch_op(op);
}


pub(crate) fn exit_reply(status: ExitStatus) -> ExitReply {
    ExitReply {
        code: status.code,
        signal: status.signal,
        success: status.success(),
    }
}


/// Copy JS-origin bytes into the write staging arena (the one permitted copy on
/// the write path; see CONTRACTS §7).
pub(crate) fn stage(reactor: &rt_ring::Reactor, arena: u32, bytes: &[u8]) {
    let base = reactor.arena_ptr(arena) as *mut u8;
    // SAFETY: the arena's slot is at least `bytes.len()` (checked by the caller)
    // and no write is in flight for this child.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len()) };
}


pub(crate) async fn write_all<F>(
    reactor: &rt_ring::Reactor,
    stash: &Stash,
    fd: i32,
    arena: u32,
    total: usize,
    mut drain: F,
) -> Result<u32, io::Error>
where
    F: FnMut(),
{
    let mut written = 0usize;
    while written < total {
        let buf = BufRef {
            arena,
            offset: written as u32,
            len: (total - written) as u32,
        };
        // Offset 0 = `write(2)` for a non-seekable fd (io_uring's rule).
        let op = reactor.submit(Op::Write {
            fd: FdRef::raw(fd),
            buf,
            offset: 0,
        })?;
        stash.expect(op);
        let c = await_op(reactor, stash, op, Instant::now() + OP_DEADLINE, &mut drain).await?;
        if c.result < 0 {
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        if c.result == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt:process: write returned 0 before the buffer was drained",
            ));
        }
        written += c.result as usize;
    }
    Ok(written as u32)
}
