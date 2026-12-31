//! Track E — filesystem and environment API.
//!
//! Owns the `op_io_*` JS ops: file I/O, `fileSignal` (via inotify), and
//! `envSignal`. Kernel access goes through `op_ring_*` (`rt_ring`); nothing
//! here wakes JS one event at a time — changes are pushed as `rt_signals`
//! updates and applied in a single batch per tick (`contracts.md` §4).
//!
//! # Layers
//!
//! * [`ops`] — the frozen `op_io_*` name constants (`contracts.md` §2). `rt-core`
//!   registers these with the engine; the base crate only names them.
//! * Async file ops on the ring — [`open`], [`read_file`], [`write_file`],
//!   [`stat`], and [`read_dir`]. Reads and writes are zero-copy: the kernel
//!   moves bytes between the file and a registered arena, and the payload is
//!   named by a `BufRef` (`file::slice` borrows it as a `&[u8]`).
//! * [`read_dir`] — directory listing. `getdents(2)` has no op in the frozen
//!   ring set, so this falls back to `std::fs` (blocking), as the plan allows.
//! * [`FileSignal`] — watch a path with inotify, wake through the ring, and push
//!   the file's new contents as a `rt_signals` update (held as a `BufRef`).
//! * [`EnvSignal`] — observe an environment variable.
//!
//! Everything is engine-free: there is no `deno_core` here. A [`Reactor`] and a
//! [`Signals`] registry are passed in by the caller.
//!
//! [`Reactor`]: rt_ring::Reactor
//! [`Signals`]: rt_signals::Signals

use std::ffi::{CString, NulError};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

/// Frozen op names owned by this crate (see `contracts.md` §2).
pub mod ops {
    /// `openat(2)` a path. Returns a raw fd.
    pub const OP_OPEN: &str = "op_io_open";
    /// `pread(2)` from an open fd.
    pub const OP_READ: &str = "op_io_read";
    /// `pwrite(2)` to an open fd.
    pub const OP_WRITE: &str = "op_io_write";
    /// `statx(2)` a path.
    pub const OP_STAT: &str = "op_io_stat";
    /// List a directory (std fallback; see [`crate::read_dir`]).
    pub const OP_READ_DIR: &str = "op_io_read_dir";
    /// Open + read a whole file (openat + read loop).
    pub const OP_READ_FILE: &str = "op_io_read_file";
    /// Open (truncate) + write a whole file.
    pub const OP_WRITE_FILE: &str = "op_io_write_file";
    /// Watch a path with inotify; produces a cell holding the file contents.
    pub const OP_FILE_SIGNAL: &str = "op_io_file_signal";
    /// Observe an environment variable; produces a cell.
    pub const OP_ENV_SIGNAL: &str = "op_io_env_signal";
    /// Create a directory and its parents.
    pub const OP_MKDIR: &str = "op_io_mkdir";
    /// Set permission bits.
    pub const OP_CHMOD: &str = "op_io_chmod";
    /// Rename or move a path.
    pub const OP_RENAME: &str = "op_io_rename";
    /// Append bytes to a file (creates it when missing).
    pub const OP_APPEND_FILE: &str = "op_io_append_file";
    /// Remove a file, symlink, or directory.
    pub const OP_REMOVE: &str = "op_io_remove";
    /// Read an environment variable once.
    pub const OP_ENV: &str = "op_io_env";
    /// Write all bytes to a raw descriptor.
    pub const OP_WRITE_FD: &str = "op_io_write_fd";
    /// Close a raw descriptor.
    pub const OP_CLOSE_FD: &str = "op_io_close_fd";
    /// Duplicate a raw descriptor with close-on-exec.
    pub const OP_DUP_FD: &str = "op_io_dup_fd";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_OPEN,
        OP_READ,
        OP_WRITE,
        OP_STAT,
        OP_READ_DIR,
        OP_READ_FILE,
        OP_WRITE_FILE,
        OP_FILE_SIGNAL,
        OP_ENV_SIGNAL,
        OP_MKDIR,
        OP_CHMOD,
        OP_RENAME,
        OP_APPEND_FILE,
        OP_REMOVE,
        OP_ENV,
        OP_WRITE_FD,
        OP_CLOSE_FD,
        OP_DUP_FD,
    ];
}

mod arena;
mod control;
mod dir;
mod env;
mod file;
mod inotify;
mod stat;
mod watch;

pub use arena::{READ_COUNT, READ_SLOT};
pub use control::{
    append_file, chmod, close_fd, dup_fd, env_value, mkdir_all, remove, rename, write_fd,
};
pub use dir::{read_dir, DirEntry, FileType};
pub use env::{env, EnvSignal};
pub use file::{open, read_file, read_file_to_vec, slice, write_file, write_file_bytes, File};
pub use stat::{stat, Stat, Timestamp};
pub use watch::{FileSignal, FILE_COUNT, FILE_SLOT};

/// The op namespace this crate owns.
pub const OP_PREFIX: &str = "op_io_";

/// Upper bound on a single file op before we give up. A local fs op that takes
/// longer than this is a bug or a hung mount, not a slow disk.
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);

/// Turn a [`NulError`] into an [`io::Error`] with a clear message.
pub(crate) fn nul_err(e: NulError) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("path contains NUL: {e}"),
    )
}

/// Convert a path to a `CString` for the `*at(2)` syscalls.
pub(crate) fn cstring(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(nul_err)
}

/// Convert a negative `-errno` completion result into an [`io::Error`].
pub(crate) fn errno(result: i32) -> io::Error {
    io::Error::from_raw_os_error(-result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_and_unique() {
        for op in ops::ALL {
            assert!(op.starts_with("op_io_"), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
        assert_eq!(ops::OP_FILE_SIGNAL, "op_io_file_signal");
        assert_eq!(ops::OP_ENV_SIGNAL, "op_io_env_signal");
        // Op ids live in one flat namespace: never reuse another track's prefix.
        for op in ops::ALL {
            for other in ["op_ring_", "op_sig_", "op_core_", "op_net_"] {
                assert!(!op.starts_with(other), "op {op} borrows {other}");
            }
        }
    }

    #[test]
    fn owns_a_namespaced_prefix() {
        assert!(OP_PREFIX.starts_with("op_"));
    }

    #[test]
    fn cstring_rejects_embedded_nul() {
        let p = Path::new("/tmp/with\0nul");
        assert!(cstring(p).is_err());
    }
}
