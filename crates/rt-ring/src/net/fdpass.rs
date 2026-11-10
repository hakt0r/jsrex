use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};

use super::last_err;

/// `struct cmsghdr` plus one `RawFd`, rounded up to pointer alignment. 64 bytes
/// is comfortably larger than `CMSG_SPACE(sizeof(int))` on every target we build
/// for.
const CMSG_BUF: usize = 64;
/// The control buffer must be aligned for `struct cmsghdr` (pointer alignment),
/// so it is carried as words rather than bytes.
const CMSG_WORDS: usize = CMSG_BUF / size_of::<u64>();

/// A connected, non-blocking, close-on-exec `AF_UNIX` stream socketpair, used to
/// pass descriptors with [`send_fd`] / [`recv_fd`].
pub fn socketpair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `fds` is a valid 2-element array.
    let rc = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
            fds.as_mut_ptr(),
        )
    };
    if rc < 0 {
        return Err(last_err());
    }
    // SAFETY: `socketpair` returned two fresh fds we own.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Send `fd` over `sock` with a one-byte frame carrying an `SCM_RIGHTS` payload.
///
/// Non-blocking: returns [`io::ErrorKind::WouldBlock`] if the peer's receive
/// buffer is full. The receiver must call [`recv_fd`] to consume the frame and
/// the descriptor it carries (fds are not automatically closed by the transport).
pub fn send_fd(sock: RawFd, fd: RawFd) -> io::Result<()> {
    let mut byte = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut cmsg_buf = [0u64; CMSG_WORDS];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    // Exactly one cmsg: `CMSG_SPACE`, not the whole buffer, or the kernel would
    // read a trailing zeroed header and reject the frame.
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as libc::c_uint) } as usize;

    // SAFETY: `msg.msg_control` points at `cmsg_buf`, and the header fits.
    let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    if cmsg.is_null() {
        return Err(io::Error::other("rt-ring: CMSG_FIRSTHDR returned null"));
    }
    // SAFETY: `cmsg` points into `cmsg_buf`.
    unsafe {
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as usize;
        std::ptr::copy_nonoverlapping(
            (&fd as *const RawFd).cast::<u8>(),
            libc::CMSG_DATA(cmsg),
            size_of::<RawFd>(),
        );
    }

    // SAFETY: `msg` describes `iov` + `cmsg_buf`, both live for the call.
    let n = unsafe { libc::sendmsg(sock, &msg, libc::MSG_NOSIGNAL) };
    if n < 0 {
        return Err(last_err());
    }
    Ok(())
}

/// Receive a descriptor previously sent with [`send_fd`].
///
/// Returns `Ok(None)` when no frame is ready (the socket is non-blocking) or the
/// peer closed. The returned [`OwnedFd`] is close-on-exec and owned by the
/// caller.
pub fn recv_fd(sock: RawFd) -> io::Result<Option<OwnedFd>> {
    let mut byte = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut cmsg_buf = [0u64; CMSG_WORDS];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = CMSG_BUF;

    // SAFETY: `msg` describes `iov` + `cmsg_buf`, both live for the call.
    let n = unsafe { libc::recvmsg(sock, &mut msg, libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC) };
    if n < 0 {
        let e = last_err();
        if e.kind() == io::ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(e);
    }
    if n == 0 {
        // Peer closed.
        return Ok(None);
    }
    if msg.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "rt-ring: descriptor frame truncated",
        ));
    }

    // SAFETY: iterate the control messages the kernel wrote into `cmsg_buf`.
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let mut fd: RawFd = -1;
                std::ptr::copy_nonoverlapping(
                    libc::CMSG_DATA(cmsg),
                    (&mut fd as *mut RawFd).cast::<u8>(),
                    size_of::<RawFd>(),
                );
                if fd >= 0 {
                    return Ok(Some(OwnedFd::from_raw_fd(fd)));
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    Ok(None)
}

/// A convenience wrapper: an [`OwnedFd`] as a raw fd, for the `RawFd` APIs here.
pub fn raw(fd: &OwnedFd) -> RawFd {
    fd.as_raw_fd()
}

/// Give up ownership of an [`OwnedFd`], returning the raw fd. Use with care:
/// the caller is now responsible for closing it.
pub fn into_raw(fd: OwnedFd) -> RawFd {
    fd.into_raw_fd()
}
