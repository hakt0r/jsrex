use super::*;

impl NetServer {
    /// Open + `mmap` a file and queue its contents as a zero-copy external
    /// segment. Returns `false` on error (the connection is closed).
    pub(crate) fn queue_file_body(&mut self, conn: &mut ConnState, path: &str) -> bool {
        let cpath = match std::ffi::CString::new(path) {
            Ok(c) => c,
            Err(_) => return false,
        };
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return false;
        }
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } < 0 || !st.st_mode & libc::S_IFMT == libc::S_IFREG {
            unsafe { libc::close(fd) };
            return false;
        }
        let len = st.st_size.max(0) as usize;
        if len == 0 {
            // Empty file: nothing to send.
            unsafe { libc::close(fd) };
            return true;
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            unsafe { libc::close(fd) };
            return false;
        }
        let arena = self.reactor.register_external(ptr as *const u8, len);
        self.close_open_tx(conn);
        conn.segments.push_back(Segment::Ext {
            arena,
            offset: 0,
            len: len as u32,
            cleanup: Some(ExtCleanup {
                fd,
                ptr: ptr as *mut u8,
                len,
            }),
        });
        true
    }
}
