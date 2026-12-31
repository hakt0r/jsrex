use std::io;
use std::mem::size_of;
use std::os::unix::io::{FromRawFd, OwnedFd, RawFd};

use io_uring::{opcode, squeue, types};

use crate::eval::Pending;
use crate::inner::Inner;
use crate::sqe::fd_new;
use crate::{
    cmsg_space, ArenaId, BufRef, FdRef, OpId, Ucred, EXTERNAL_BASE, FD_RECV_BUF_GROUP,
    MAX_PASSED_FDS, RECVMSG_FD_CONTROL_LEN, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN,
    UDP_RECV_BUF_GROUP,
};

/// A kernel-visible `msghdr` for `sendmsg`/`recvmsg`, owning its `iovec` and
/// name/control buffers inline so their addresses stay valid while in flight.
pub(crate) struct MsgHdr {
    pub(crate) hdr: libc::msghdr,
    pub(crate) iov: [libc::iovec; 1],
    pub(crate) name: Vec<u8>,
    pub(crate) control: Vec<u64>,
}

impl std::fmt::Debug for MsgHdr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MsgHdr")
            .field("name_len", &self.name.len())
            .finish()
    }
}

impl MsgHdr {
    pub(crate) fn new() -> Self {
        // SAFETY: `msghdr`/`iovec` are plain-old-data; a zeroed value is valid.
        Self {
            hdr: unsafe { std::mem::zeroed() },
            iov: [libc::iovec {
                iov_base: std::ptr::null_mut(),
                iov_len: 0,
            }],
            name: Vec::new(),
            control: Vec::new(),
        }
    }

    /// Attach `fds` as one `SCM_RIGHTS` control message. The control buffer is
    /// owned here and stays valid while the op is in flight.
    pub(crate) fn set_fds(&mut self, fds: &[RawFd]) -> io::Result<()> {
        if fds.is_empty() {
            self.hdr.msg_control = std::ptr::null_mut();
            self.hdr.msg_controllen = 0;
            return Ok(());
        }
        if fds.len() > MAX_PASSED_FDS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many descriptors in one sendmsg",
            ));
        }
        let bytes = fds.len() * size_of::<RawFd>();
        let len = cmsg_space(bytes);
        self.control = vec![0u64; len.div_ceil(size_of::<u64>())];
        self.hdr.msg_control = self.control.as_mut_ptr().cast();
        self.hdr.msg_controllen = len as usize;
        // SAFETY: `control` is large enough for `CMSG_SPACE(bytes)` and stays
        // live while the op is in flight.
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&self.hdr);
            if cmsg.is_null() {
                return Err(io::Error::other("rt-ring: CMSG_FIRSTHDR returned null"));
            }
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(bytes as u32) as usize;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr().cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                bytes,
            );
        }
        Ok(())
    }
}

// SAFETY: `MsgHdr` is plain-old-data plus buffers it owns; its raw pointers name
// its own inline `iov`/`name`/`control` and arena memory. It moves only together
// with the `Reactor` that owns the ring, so no thread ever shares it.
unsafe impl Send for MsgHdr {}

/// Resolve a [`BufRef`] to `(base pointer, slot size, slot index)` in `inner`.
pub(crate) fn resolve_ref(inner: &Inner, r: BufRef) -> io::Result<(*const u8, usize, u32)> {
    if r.arena >= EXTERNAL_BASE {
        let ext =
            inner.ext.get(&r.arena).copied().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "unknown external arena")
            })?;
        if r.offset as usize + r.len as usize > ext.len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "external buf ref out of bounds",
            ));
        }
        return Ok((ext.ptr, ext.len.max(1), 0));
    }
    let a = inner
        .arena(r.arena)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "unknown arena"))?;
    let end = r.offset as usize + r.len as usize;
    if end > a.mem.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "buf ref out of arena bounds",
        ));
    }
    let slot = a
        .slot_of(r.offset)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "buf ref offset invalid"))?;
    Ok((a.mem.as_ptr(), a.slot, slot))
}

/// `sendmsg(2)` from an arena [`BufRef`] to `addr` (raw `sockaddr` bytes).
pub(crate) fn build_send_to(
    id: OpId,
    fd: FdRef,
    buf: BufRef,
    addr: Vec<u8>,
    inner: &mut Inner,
) -> io::Result<(squeue::Entry, Pending)> {
    let (base, _slot_size, slot) = resolve_ref(inner, buf)?;
    // SAFETY: `resolve_ref` checked the ref lies within the arena.
    let ptr = unsafe { base.add(buf.offset as usize) };
    let mut msg = Box::new(MsgHdr::new());
    msg.name = addr;
    msg.iov[0] = libc::iovec {
        iov_base: ptr as *mut libc::c_void,
        iov_len: buf.len as usize,
    };
    msg.hdr.msg_name = msg.name.as_mut_ptr() as *mut libc::c_void;
    msg.hdr.msg_namelen = msg.name.len() as libc::socklen_t;
    msg.hdr.msg_iov = msg.iov.as_mut_ptr();
    msg.hdr.msg_iovlen = 1;
    let entry = fd_new!(fd, opcode::SendMsg::new, &msg.hdr as *const libc::msghdr)
        .build()
        .user_data(id);
    inner.acquire(buf.arena, slot);
    Ok((
        entry,
        Pending::SendMsg {
            hold: Some((buf.arena, slot)),
            _msg: msg,
        },
    ))
}

/// `sendmsg(2)` on a connected socket with `fds` attached via `SCM_RIGHTS`.
pub(crate) fn build_send_fds(
    id: OpId,
    fd: FdRef,
    buf: BufRef,
    fds: Vec<RawFd>,
    inner: &mut Inner,
) -> io::Result<(squeue::Entry, Pending)> {
    let (base, _slot_size, slot) = resolve_ref(inner, buf)?;
    // SAFETY: `resolve_ref` checked the ref lies within the arena.
    let ptr = unsafe { base.add(buf.offset as usize) };
    let mut msg = Box::new(MsgHdr::new());
    msg.iov[0] = libc::iovec {
        iov_base: ptr as *mut libc::c_void,
        iov_len: buf.len as usize,
    };
    msg.hdr.msg_iov = msg.iov.as_mut_ptr();
    msg.hdr.msg_iovlen = 1;
    msg.set_fds(&fds)?;
    let entry = fd_new!(fd, opcode::SendMsg::new, &msg.hdr as *const libc::msghdr)
        .flags(libc::MSG_NOSIGNAL as u32)
        .build()
        .user_data(id);
    inner.acquire(buf.arena, slot);
    Ok((
        entry,
        Pending::SendMsgFd {
            hold: Some((buf.arena, slot)),
            _msg: msg,
        },
    ))
}

/// Multishot `recvmsg(2)` from the UDP provided-buffer group.
pub(crate) fn build_recv_msg_udp(
    id: OpId,
    fd: FdRef,
    inner: &mut Inner,
) -> io::Result<(squeue::Entry, Pending)> {
    if inner.udp_recv.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no UDP recv buffer group registered; call ensure_udp_recv_arena first",
        ));
    }
    let mut msg = Box::new(MsgHdr::new());
    msg.hdr.msg_namelen = RECVMSG_NAME_LEN as libc::socklen_t;
    let entry = fd_new!(
        fd,
        opcode::RecvMsgMulti::new,
        &msg.hdr as *const libc::msghdr,
        UDP_RECV_BUF_GROUP
    )
    .build()
    .user_data(id);
    Ok((entry, Pending::RecvMsg { _msg: msg }))
}

/// Multishot `recvmsg(2)` from the fd-passing provided-buffer group.
pub(crate) fn build_recv_msg_fd(
    id: OpId,
    fd: FdRef,
    empty_ok: bool,
    inner: &mut Inner,
) -> io::Result<(squeue::Entry, Pending)> {
    if inner.fd_recv.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no fd-passing recv buffer group registered; call ensure_fd_recv_arena first",
        ));
    }
    let mut msg = Box::new(MsgHdr::new());
    msg.hdr.msg_namelen = RECVMSG_NAME_LEN as libc::socklen_t;
    msg.hdr.msg_controllen = RECVMSG_FD_CONTROL_LEN as _;
    let entry = fd_new!(
        fd,
        opcode::RecvMsgMulti::new,
        &msg.hdr as *const libc::msghdr,
        FD_RECV_BUF_GROUP
    )
    .flags(libc::MSG_CMSG_CLOEXEC as u32)
    .build()
    .user_data(id);
    Ok((
        entry,
        Pending::RecvMsgFd {
            _msg: msg,
            empty_ok,
        },
    ))
}

/// Parse one multishot-`recvmsg` provided buffer: the kernel writes an
/// `io_uring_recvmsg_out` header, then fixed name and control fields, then the
/// payload. Returns the payload [`BufRef`] and descriptors from `SCM_RIGHTS`.
pub(crate) fn recvmsg_parts(
    inner: &Inner,
    arena: ArenaId,
    slot_size: usize,
    bid: u16,
    result: i32,
    name_len: usize,
    control_len: usize,
) -> Option<(BufRef, Vec<OwnedFd>, Option<Ucred>)> {
    if result < 0 || slot_size == 0 {
        return None;
    }
    let base = bid as usize * slot_size;
    let control_start = base
        .checked_add(RECVMSG_HEADER_LEN as usize)?
        .checked_add(name_len)?;
    let payload_start = control_start.checked_add(control_len)?;
    let slot_end = base.checked_add(slot_size)?;
    if payload_start > slot_end {
        return None;
    }
    let a = inner.arena(arena)?;
    if slot_end > a.mem.len() {
        return None;
    }
    // SAFETY: `base + RECVMSG_HEADER_LEN <= slot_end <= a.mem.len()`.
    let header = unsafe {
        std::slice::from_raw_parts(a.mem.as_ptr().add(base), RECVMSG_HEADER_LEN as usize)
    };
    let control_seen = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let payload_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if payload_start + payload_len > slot_end {
        return None;
    }
    let control_used = control_seen.min(control_len);
    let (fds, cred) = if control_used > 0 {
        // SAFETY: `control_start + control_used <= payload_start <= slot_end`.
        let control = unsafe {
            std::slice::from_raw_parts(a.mem.as_ptr().add(control_start), control_used)
        };
        parse_control(control)
    } else {
        (Vec::new(), None)
    };
    Some((
        BufRef {
            arena,
            offset: payload_start as u32,
            len: payload_len as u32,
        },
        fds,
        cred,
    ))
}

/// Extract `SCM_RIGHTS` descriptors and `SCM_CREDENTIALS` from a control buffer.
fn parse_control(control: &[u8]) -> (Vec<OwnedFd>, Option<Ucred>) {
    let mut fds = Vec::new();
    let mut cred = None;
    if control.len() < cmsg_space(0) {
        return (fds, cred);
    }
    let mut hdr: libc::msghdr = unsafe { std::mem::zeroed() };
    hdr.msg_control = control.as_ptr() as *mut libc::c_void;
    hdr.msg_controllen = control.len() as _;
    // SAFETY: `hdr` describes `control`, which is live for the loop.
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&hdr);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET {
                let data_len =
                    ((*cmsg).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
                match (*cmsg).cmsg_type {
                    libc::SCM_RIGHTS => {
                        let count = data_len / size_of::<RawFd>();
                        let data = libc::CMSG_DATA(cmsg);
                        for index in 0..count {
                            let mut fd: RawFd = -1;
                            std::ptr::copy_nonoverlapping(
                                data.add(index * size_of::<RawFd>()),
                                (&mut fd as *mut RawFd).cast::<u8>(),
                                size_of::<RawFd>(),
                            );
                            if fd >= 0 {
                                fds.push(OwnedFd::from_raw_fd(fd));
                            }
                        }
                    }
                    libc::SCM_CREDENTIALS if data_len >= size_of::<libc::ucred>() => {
                        let mut raw: libc::ucred = std::mem::zeroed();
                        std::ptr::copy_nonoverlapping(
                            libc::CMSG_DATA(cmsg),
                            (&mut raw as *mut libc::ucred).cast::<u8>(),
                            size_of::<libc::ucred>(),
                        );
                        cred = Some(Ucred {
                            pid: raw.pid,
                            uid: raw.uid,
                            gid: raw.gid,
                        });
                    }
                    _ => {}
                }
            }
            cmsg = libc::CMSG_NXTHDR(&hdr, cmsg);
        }
    }
    (fds, cred)
}
