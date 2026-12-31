use super::*;

#[op2]
#[serde]
pub(crate) fn op_ring_send(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    #[serde] buf: BufRefArg,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Send {
        fd: fd_ref(fd, fixed),
        buf: buf.into(),
    })?;
    Ok((op, cell))
}


#[op2]
#[serde]
pub(crate) fn op_ring_connect(
    state: &mut OpState,
    fd: i32,
    fixed: bool,
    #[buffer] addr: &[u8],
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Connect {
        fd: fd_ref(fd, fixed),
        addr: addr.to_vec(),
    })?;
    Ok((op, cell))
}


#[op2]
#[serde]
pub(crate) fn op_ring_timeout(state: &mut OpState, #[smi] ms: u32) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Timeout {
        duration: Duration::from_millis(u64::from(ms)),
    })?;
    Ok((op, cell))
}


#[op2]
#[serde]
pub(crate) fn op_ring_wait_fd(
    state: &mut OpState,
    fd: i32,
    events: u32,
    multishot: bool,
) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::WaitFd {
        fd: fd_ref(fd, false),
        events,
        multishot,
    })?;
    Ok((op, cell))
}

#[op2]
#[serde]
pub(crate) fn op_ring_cancel(state: &mut OpState, target: f64) -> Result<Submitted, io::Error> {
    let (op, cell) = state.borrow_mut::<RuntimeState>().submit(Op::Cancel {
        target: target as OpId,
    })?;
    Ok((op, cell))
}
