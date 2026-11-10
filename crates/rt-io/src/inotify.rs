//! Minimal inotify wrapper: create the fd and classify events.
//!
//! The fd is created non-blocking + close-on-exec. It is never read with a
//! blocking `read(2)` from here: the watch is armed as a ring `Read`, which
//! parks the op and completes when the fd becomes readable — one wake per event
//! batch, not one JS call per event. The non-blocking direct reads are only
//! used to sweep a burst after a ring read has already completed (see
//! `watch.rs`), which is safe because no ring read is armed at that moment.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;

/// Byte size of the fixed header of `struct inotify_event`.
const HEADER: usize = 16;

/// Create an inotify instance.
pub fn init() -> io::Result<RawFd> {
    // SAFETY: plain flags.
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(fd)
    }
}

/// Add a watch. Returns the watch descriptor, or an error (e.g. `ENOENT`).
pub fn add_watch(fd: RawFd, path: &std::ffi::CStr, mask: u32) -> io::Result<i32> {
    // SAFETY: `path` is a valid NUL-terminated C string for the call's duration.
    let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
    if wd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(wd)
    }
}

/// Remove a watch. Best-effort; errors are ignored by callers.
pub fn rm_watch(fd: RawFd, wd: i32) {
    // SAFETY: plain call; a bad wd just returns an error we ignore.
    unsafe {
        libc::inotify_rm_watch(fd, wd);
    }
}

/// The result of scanning one buffer of inotify events.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    /// At least one event may have changed the watched path.
    pub relevant: bool,
    /// The file watch was removed by the kernel (`IN_IGNORED`); re-arm it.
    pub file_dropped: bool,
    /// The directory watch was removed by the kernel; re-arm it.
    pub dir_dropped: bool,
}

/// Scan `data` for events relevant to `(file_wd, dir_wd, name)`.
///
/// The raw `struct inotify_event` walk uses native byte order, which is correct
/// for inotify's ABI. `name` is the basename of the watched path; directory
/// events are only relevant when the embedded name matches it.
pub fn scan(data: &[u8], file_wd: Option<i32>, dir_wd: Option<i32>, name: Option<&OsStr>) -> Scan {
    let mut out = Scan::default();
    let mut i = 0usize;
    while i + HEADER <= data.len() {
        let wd = i32::from_ne_bytes(data[i..i + 4].try_into().unwrap());
        let mask = u32::from_ne_bytes(data[i + 4..i + 8].try_into().unwrap());
        let len = u32::from_ne_bytes(data[i + 12..i + 16].try_into().unwrap()) as usize;
        let name_start = i + HEADER;
        let name_end = name_start.saturating_add(len).min(data.len());
        let name_bytes = &data[name_start..name_end];
        i = name_start + len;

        // Overflow means we may have lost events; treat it as "anything".
        if mask & libc::IN_Q_OVERFLOW != 0 {
            out.relevant = true;
        }

        if mask & libc::IN_IGNORED != 0 {
            if Some(wd) == file_wd {
                out.file_dropped = true;
            }
            if Some(wd) == dir_wd {
                out.dir_dropped = true;
            }
        }

        if Some(wd) == file_wd && mask & FILE_RELEVANT != 0 {
            out.relevant = true;
        }
        if Some(wd) == dir_wd && name_matches(name_bytes, name) && mask & DIR_RELEVANT != 0 {
            out.relevant = true;
        }
    }
    out
}

/// Events on the watched file itself that change its contents or identity.
pub const FILE_RELEVANT: u32 = libc::IN_MODIFY
    | libc::IN_ATTRIB
    | libc::IN_CLOSE_WRITE
    | libc::IN_DELETE
    | libc::IN_DELETE_SELF
    | libc::IN_MOVED_FROM
    | libc::IN_MOVE_SELF;

/// Events on the parent directory that may change the watched path. Always
/// filtered by basename.
pub const DIR_RELEVANT: u32 = libc::IN_CREATE
    | libc::IN_MOVED_TO
    | libc::IN_MOVED_FROM
    | libc::IN_DELETE
    | libc::IN_MODIFY
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB;

/// Whether `name_bytes` (NUL-padded) equals `name`.
fn name_matches(name_bytes: &[u8], name: Option<&OsStr>) -> bool {
    let Some(name) = name else {
        return false;
    };
    let end = name_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(name_bytes.len());
    &name_bytes[..end] == name.as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one `struct inotify_event` with an optional name.
    fn event(wd: i32, mask: u32, name: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&wd.to_ne_bytes());
        v.extend_from_slice(&mask.to_ne_bytes());
        v.extend_from_slice(&0u32.to_ne_bytes()); // cookie
        let padded = (name.len() + 1 + 3) & !3; // NUL + 4-byte alignment
        v.extend_from_slice(&(padded as u32).to_ne_bytes());
        v.extend_from_slice(name);
        v.resize(v.len() + (padded - name.len()), 0);
        v
    }

    #[test]
    fn file_events_are_relevant() {
        let data = event(5, libc::IN_MODIFY, &[]);
        assert!(scan(&data, Some(5), None, None).relevant);
        // A different wd is not ours.
        assert!(!scan(&data, Some(6), None, None).relevant);
    }

    #[test]
    fn dir_events_are_filtered_by_name() {
        let data = event(7, libc::IN_MOVED_TO, b"config.toml");
        assert!(scan(&data, None, Some(7), Some(OsStr::new("config.toml"))).relevant);
        assert!(!scan(&data, None, Some(7), Some(OsStr::new("other.toml"))).relevant);
    }

    #[test]
    fn overflow_is_always_relevant() {
        let data = event(-1, libc::IN_Q_OVERFLOW, &[]);
        assert!(scan(&data, Some(5), Some(7), Some(OsStr::new("x"))).relevant);
    }

    #[test]
    fn ignored_marks_the_watch_dropped() {
        let data = event(5, libc::IN_IGNORED, &[]);
        let s = scan(&data, Some(5), None, None);
        assert!(s.file_dropped);
        assert!(!s.dir_dropped);
    }

    #[test]
    fn multiple_events_in_one_buffer() {
        let mut data = event(5, libc::IN_MODIFY, &[]);
        data.extend_from_slice(&event(7, libc::IN_CREATE, b"hit"));
        assert!(scan(&data, None, Some(7), Some(OsStr::new("hit"))).relevant);
    }
}
