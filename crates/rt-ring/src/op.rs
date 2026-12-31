use std::ffi::CString;
use std::io;
use std::os::unix::io::RawFd;
use std::time::Duration;

use io_uring::{opcode, squeue, types};

use crate::eval::{MsgHdr, Pending};
use crate::inner::Inner;
use crate::sqe::fd_new;
use crate::{
    BufRef, FdRef, OpId, EXTERNAL_BASE, RECVMSG_NAME_LEN, RECV_BUF_GROUP, UDP_RECV_BUF_GROUP,
};

/// An operation to submit to the ring.
///
/// `Read` is gone; use [`Reactor::submit_read_into`](crate::Reactor::submit_read_into),
/// which writes directly into an arena slot and yields a [`BufRef`].
/// `Write`/`Send` read directly from an arena via a [`BufRef`] — nothing is
/// copied at submit.
#[derive(Debug)]
pub enum Op {
    /// Do nothing. Useful for testing the ring itself.
    Nop,
    /// Sleep for `duration`; completes with `result == -ETIME`.
    Timeout { duration: Duration },
    /// `openat(2)`. Completes with the new fd as `result`.
    OpenAt {
        dirfd: RawFd,
        path: CString,
        flags: i32,
        mode: u32,
    },
    /// `pwrite(2)` from an arena [`BufRef`]. Completes with the byte count.
    Write { fd: FdRef, buf: BufRef, offset: u64 },
    /// `statx(2)`. The raw `struct statx` lands in an arena and is delivered as
    /// a [`BufRef`] via [`Reactor::take_refs`](crate::Reactor::take_refs).
    Statx {
        dirfd: RawFd,
        path: CString,
        flags: i32,
        mask: u32,
    },
    /// `accept4(2)`. With `multishot`, a single submission keeps producing
    /// completions (each with the new fd as `result`) until it errors or is
    /// cancelled; the CQE `MORE` flag says whether it will continue.
    Accept {
        fd: FdRef,
        multishot: bool,
        flags: i32,
    },
    /// Multishot `recv(2)` from the provided-buffer ring. One submission
    /// services many packets; each completion yields a [`BufRef`].
    Recv { fd: FdRef },
    /// One-shot `recv(2)` into an owned arena range. The kernel writes plaintext
    /// for a kTLS socket, where multishot provided-buffer recv never completes.
    RecvOne { fd: FdRef, buf: BufRef },
    /// `send(2)` from an arena [`BufRef`]. Completes with the byte count.
    Send { fd: FdRef, buf: BufRef },
    /// `splice(2)` from a file descriptor (`src`, at `src_off`) to a socket
    /// (`dst`), for zero-copy file serving (no user-space copy). Completes with
    /// the byte count. `dst` uses the current file offset (`off_out = -1`).
    Splice {
        src: FdRef,
        src_off: i64,
        dst: FdRef,
        len: u32,
        flags: u32,
    },
    /// `connect(2)`. `addr` holds the raw `sockaddr` bytes.
    Connect { fd: FdRef, addr: Vec<u8> },
    /// `sendto(2)` from an arena [`BufRef`] to `addr` (raw `sockaddr` bytes).
    /// Completes with the byte count.
    SendTo {
        fd: FdRef,
        buf: BufRef,
        addr: Vec<u8>,
    },
    /// Multishot `recvmsg(2)` from the provided-buffer ring, capturing the
    /// source address. Each completion yields a [`BufRef`] naming the payload;
    /// the source address is read back with
    /// [`recvmsg_source`](crate::net::recvmsg_source).
    RecvMsg { fd: FdRef },
    /// Generic fd readiness via `POLL_ADD` (no payload is consumed). One-shot
    /// yields the `revents` bitmask once; `multishot` keeps producing masks
    /// until cancelled or it errors (`IORING_CQE_F_MORE` says it stays armed).
    WaitFd {
        fd: FdRef,
        events: u32,
        multishot: bool,
    },
    /// Cancel an in-flight operation by its [`OpId`].
    Cancel { target: OpId },
}

/// Resolve a [`BufRef`] to `(base pointer, slot size, slot index)` in `inner`.
fn resolve_ref(inner: &Inner, r: BufRef) -> io::Result<(*const u8, usize, u32)> {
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

/// Build the SQE and [`Pending`] owner for an [`Op`].
pub(crate) fn build_op(
    id: OpId,
    op: Op,
    inner: &mut Inner,
) -> io::Result<(squeue::Entry, Pending)> {
    let (entry, pending) = match op {
        Op::Nop => (opcode::Nop::new().build().user_data(id), Pending::Nop),

        Op::Timeout { duration } => {
            let ts = Box::new(types::Timespec::from(duration));
            let entry = opcode::Timeout::new(&*ts as *const types::Timespec)
                .count(0)
                .build()
                .user_data(id);
            (entry, Pending::Timeout { _ts: ts })
        }

        Op::OpenAt {
            dirfd,
            path,
            flags,
            mode,
        } => {
            let entry = opcode::OpenAt::new(types::Fd(dirfd), path.as_ptr())
                .flags(flags)
                .mode(mode)
                .build()
                .user_data(id);
            (entry, Pending::OpenAt { _path: path })
        }

        Op::Write { fd, buf, offset } => {
            let (base, _slot_size, slot) = resolve_ref(inner, buf)?;
            let fixed = inner.arena(buf.arena).and_then(|a| a.fixed_index);
            // SAFETY: `resolve_ref` checked the ref lies within the arena.
            let ptr = unsafe { base.add(buf.offset as usize) };
            let entry = match fixed {
                Some(idx) => fd_new!(fd, opcode::WriteFixed::new, ptr, buf.len, idx)
                    .offset(offset)
                    .build()
                    .user_data(id),
                // Non-fixed fallback: writes read from the arena pointer.
                None => fd_new!(fd, opcode::Write::new, ptr, buf.len)
                    .offset(offset)
                    .build()
                    .user_data(id),
            };
            inner.acquire(buf.arena, slot);
            (
                entry,
                Pending::Write {
                    hold: Some((buf.arena, slot)),
                },
            )
        }

        Op::Statx {
            dirfd,
            path,
            flags,
            mask,
        } => {
            // Write the result straight into a free statx-arena slot.
            let arena = inner.statx_arena;
            let slot_size = inner.arena(arena).map(|a| a.slot).unwrap_or(0);
            let slot = inner
                .arena(arena)
                .and_then(|a| a.refs.iter().position(|&r| r == 0))
                .map(|p| p as u32)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::WouldBlock, "no free statx arena slot")
                })?;
            let base = inner.arena_base(arena).unwrap_or(std::ptr::null());
            let ptr = unsafe { base.add(slot as usize * slot_size) as *mut u8 };
            let entry = opcode::Statx::new(types::Fd(dirfd), path.as_ptr(), ptr as *mut _)
                .flags(flags)
                .mask(mask)
                .build()
                .user_data(id);
            inner.acquire(arena, slot);
            (
                entry,
                Pending::Statx {
                    arena,
                    slot,
                    _path: path,
                },
            )
        }

        Op::Accept {
            fd,
            multishot,
            flags,
        } => {
            let entry = if multishot {
                fd_new!(fd, opcode::AcceptMulti::new)
                    .flags(flags)
                    .build()
                    .user_data(id)
            } else {
                fd_new!(
                    fd,
                    opcode::Accept::new,
                    std::ptr::null_mut(),
                    std::ptr::null_mut()
                )
                .flags(flags)
                .build()
                .user_data(id)
            };
            (entry, Pending::Accept)
        }

        Op::Recv { fd } => {
            if inner.recv.is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "no recv arena registered; call register_arena first",
                ));
            }
            let entry = fd_new!(fd, opcode::RecvMulti::new, RECV_BUF_GROUP)
                .build()
                .user_data(id);
            (entry, Pending::RecvMulti)
        }

        Op::RecvOne { fd, buf } => {
            let (base, _slot_size, _slot) = resolve_ref(inner, buf)?;
            // SAFETY: `resolve_ref` checked the range lies within the arena, which
            // is pinned for the reactor's lifetime.
            let ptr = unsafe { base.add(buf.offset as usize) }.cast_mut();
            let entry = fd_new!(fd, opcode::Recv::new, ptr, buf.len)
                .build()
                .user_data(id);
            (entry, Pending::RecvOne)
        }

        Op::Send { fd, buf } => {
            let (base, _slot_size, slot) = resolve_ref(inner, buf)?;
            // SAFETY: `resolve_ref` checked the ref lies within the arena.
            let ptr = unsafe { base.add(buf.offset as usize) };
            let entry = fd_new!(fd, opcode::Send::new, ptr, buf.len)
                .build()
                .user_data(id);
            inner.acquire(buf.arena, slot);
            (
                entry,
                Pending::Send {
                    hold: Some((buf.arena, slot)),
                },
            )
        }

        Op::Splice {
            src,
            src_off,
            dst,
            len,
            flags,
        } => {
            let (FdRef::Raw(s), FdRef::Raw(d)) = (src, dst) else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "splice requires raw file descriptors",
                ));
            };
            let entry = opcode::Splice::new(types::Fd(s), src_off, types::Fd(d), -1, len)
                .flags(flags)
                .build()
                .user_data(id);
            (entry, Pending::Splice)
        }

        Op::Connect { fd, addr } => {
            let ptr = addr.as_ptr();
            let len = addr.len() as u32;
            let entry = fd_new!(fd, opcode::Connect::new, ptr as *const _, len)
                .build()
                .user_data(id);
            (entry, Pending::Connect { _addr: addr })
        }

        Op::SendTo { fd, buf, addr } => {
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
            (
                entry,
                Pending::SendMsg {
                    hold: Some((buf.arena, slot)),
                    _msg: msg,
                },
            )
        }

        Op::RecvMsg { fd } => {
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
            (entry, Pending::RecvMsg { _msg: msg })
        }

        Op::WaitFd {
            fd,
            events,
            multishot,
        } => {
            let entry = fd_new!(fd, opcode::PollAdd::new, events)
                .multi(multishot)
                .build()
                .user_data(id);
            (entry, Pending::WaitFd)
        }

        Op::Cancel { target } => (
            opcode::AsyncCancel::new(target).build().user_data(id),
            Pending::Cancel,
        ),
    };

    Ok((entry, pending))
}
