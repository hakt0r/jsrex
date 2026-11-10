use std::os::unix::io::RawFd;

use rt_ring::{Completion, OpId};

use crate::inotify;

use super::FileSignal;

pub(super) fn on_watch_completion(fs: &mut FileSignal, c: &Completion) {
    fs.watch = None;
    if c.result <= 0 {
        let _ = fs.reactor.take_refs(c.op);
        return;
    }
    take_and_scan(fs, c.op);
    sweep(fs);
    super::watches::arm_watches(fs);
}

fn take_and_scan(fs: &mut FileSignal, op: OpId) {
    if let Some(r) = fs.reactor.take_refs(op).into_iter().next() {
        let scan = scan(fs, crate::file::slice(&fs.reactor, r));
        fs.reactor.release(r);
        apply_scan(fs, scan);
    }
}

/// Non-blocking sweep of the inotify fd for events queued behind the ring
/// read. Must only run when no ring read is armed.
fn sweep(fs: &mut FileSignal) {
    let mut buf = [0u8; 8192];
    while let Some(n) = read_events(fs.fd, &mut buf) {
        let scan = scan(fs, &buf[..n]);
        apply_scan(fs, scan);
    }
}

fn read_events(fd: RawFd, buf: &mut [u8]) -> Option<usize> {
    // SAFETY: `fd` is our inotify instance, `buf` is valid for its length.
    let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
    (n > 0).then_some(n as usize)
}

fn scan(fs: &FileSignal, data: &[u8]) -> inotify::Scan {
    inotify::scan(data, fs.file_wd, fs.dir_wd, fs.name.as_deref())
}

fn apply_scan(fs: &mut FileSignal, scan: inotify::Scan) {
    if scan.file_dropped {
        fs.file_wd = None;
    }
    if scan.dir_dropped {
        fs.dir_wd = None;
    }
    if scan.relevant {
        mark_dirty(fs);
    }
}

fn mark_dirty(fs: &mut FileSignal) {
    fs.events += 1;
    fs.dirty = true;
}
