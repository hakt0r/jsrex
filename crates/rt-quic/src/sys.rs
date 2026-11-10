use std::os::unix::io::RawFd;

/// Close a descriptor, ignoring `EBADF` (best-effort teardown).
pub(crate) fn close(fd: RawFd) {
    if fd >= 0 {
        // SAFETY: `fd` is a descriptor we own; closing it once is correct.
        unsafe {
            libc::close(fd);
        }
    }
}
