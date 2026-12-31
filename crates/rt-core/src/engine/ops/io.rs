use super::super::BufRefArg;
use deno_core::JsBuffer;
use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;

use deno_core::op2;
use deno_core::OpState;
use rt_io::{EnvSignal, FileSignal};

use super::super::RuntimeState;

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StatReply {
    size: u64,
    blocks: u64,
    #[serde(rename = "blockSize")]
    block_size: u32,
    mode: u16,
    nlink: u32,
    uid: u32,
    gid: u32,
    ino: u64,
    is_file: bool,
    is_dir: bool,
    is_symlink: bool,
    #[serde(rename = "mtime")]
    mtime: f64,
    #[serde(rename = "atime")]
    atime: f64,
}

/// `op_io_read_file` — read a whole file, zero-copy.
///
/// Returns a [`BufRef`]; JS materializes a `Uint8Array` view over the arena and
/// owns the ref (`core.release(view)` / GC). The whole file is returned: a file
/// that fits a shared-arena slot is read there, and a larger file is read into a
/// dedicated, file-sized arena by `rt-io` (`read_file`), still as one `BufRef`.
#[op2]
#[serde]
pub(crate) async fn op_io_read_file(
    state: Rc<RefCell<OpState>>,
    #[string] path: String,
) -> Result<BufRefArg, io::Error> {
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let r = rt_io::read_file(&reactor, &path).await?;
    Ok(BufRefArg::from(r))
}

/// `op_io_write_file` — create/truncate and write a whole file through the ring.
///
/// JS bytes are staged into an arena (sized to the data) and written from there
/// by the kernel. The staging copy is JS-origin data (not a kernel→JS payload),
/// so it is outside the zero-copy invariant (contracts.md §7). Handled entirely
/// by `rt-io`, which sizes and caches the staging arena so writes are not capped
/// at one slot.
#[op2]
pub(crate) async fn op_io_write_file(
    state: Rc<RefCell<OpState>>,
    #[string] path: String,
    #[buffer] data: JsBuffer,
) -> Result<(), io::Error> {
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    rt_io::write_file_bytes(&reactor, &path, &data).await
}

/// `op_io_stat` — `statx(2)` a path through the ring; metadata decoded natively
/// (a `struct statx` is metadata, not a payload, so this is not a hot-path copy).
#[op2]
#[serde]
pub(crate) async fn op_io_stat(
    state: Rc<RefCell<OpState>>,
    #[string] path: String,
) -> Result<StatReply, io::Error> {
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let r = rt_io::stat(&reactor, &path).await?;
    let stat = rt_io::Stat::from_ref(&reactor, r)?;
    reactor.release(r);
    Ok(StatReply {
        size: stat.size,
        blocks: stat.blocks,
        block_size: stat.blksize,
        mode: stat.mode,
        nlink: stat.nlink,
        uid: stat.uid,
        gid: stat.gid,
        ino: stat.ino,
        is_file: stat.is_file(),
        is_dir: stat.is_dir(),
        is_symlink: stat.is_symlink(),
        mtime: stat.mtime.as_secs_f64(),
        atime: stat.atime.as_secs_f64(),
    })
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct DirEntryReply {
    name: String,
    path: String,
    kind: String,
}

/// `op_io_read_dir` — list a directory (blocking std fallback; see rt-io docs).
#[op2]
#[serde]
pub(crate) fn op_io_read_dir(#[string] path: String) -> Result<Vec<DirEntryReply>, io::Error> {
    let entries = rt_io::read_dir(&path)?;
    Ok(entries
        .into_iter()
        .map(|entry| DirEntryReply {
            name: entry.name.to_string_lossy().into_owned(),
            path: entry.path.to_string_lossy().into_owned(),
            kind: match entry.file_type {
                Some(rt_io::FileType::File) => "file",
                Some(rt_io::FileType::Dir) => "dir",
                Some(rt_io::FileType::Symlink) => "symlink",
                Some(rt_io::FileType::Other) | None => "other",
            }
            .to_string(),
        })
        .collect())
}

/// `op_io_file_signal` — watch a path with inotify; returns the cell holding its
/// contents. The tick drains the inotify read and writes the file's bytes
/// through `Signals::set`; JS binds the cell with `op_sig_watch`.
#[op2(fast)]
pub(crate) fn op_io_file_signal(
    state: &mut OpState,
    #[string] path: String,
) -> Result<u32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let reactor = Arc::clone(&rt.reactor);
    let watcher = FileSignal::new(reactor, &mut rt.signals, path)?;
    let cell = watcher.cell();
    rt.files.insert(cell, watcher);
    Ok(cell)
}

/// `op_io_env_signal` — observe an environment variable; returns its cell.
#[op2(fast)]
pub(crate) fn op_io_env_signal(state: &mut OpState, #[string] key: String) -> u32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let watcher = EnvSignal::new(&mut rt.signals, key);
    let cell = watcher.cell();
    rt.envs.insert(cell, watcher);
    cell
}

/// `op_io_mkdir` — create a directory and its parents.
#[op2(fast)]
pub(crate) fn op_io_mkdir(#[string] path: String) -> Result<(), io::Error> {
    rt_io::mkdir_all(&path)
}

/// `op_io_chmod` — set permission bits (e.g. `0o600` on a private key).
#[op2(fast)]
pub(crate) fn op_io_chmod(#[string] path: String, #[smi] mode: u32) -> Result<(), io::Error> {
    rt_io::chmod(&path, mode)
}

/// `op_io_rename` — rename or move a path.
#[op2(fast)]
pub(crate) fn op_io_rename(#[string] from: String, #[string] to: String) -> Result<(), io::Error> {
    rt_io::rename(&from, &to)
}

/// `op_io_append_file` — append one chunk to a file, creating it if missing.
#[op2(fast)]
pub(crate) fn op_io_append_file(
    #[string] path: String,
    #[buffer] data: &[u8],
) -> Result<(), io::Error> {
    rt_io::append_file(&path, data)
}

/// `op_io_remove` — remove a file, symlink, or directory.
#[op2(fast)]
pub(crate) fn op_io_remove(#[string] path: String, recursive: bool) -> Result<(), io::Error> {
    rt_io::remove(&path, recursive)
}

/// `op_io_env` — read an environment variable once.
#[op2]
#[string]
pub(crate) fn op_io_env(#[string] key: String) -> Option<String> {
    rt_io::env_value(&key)
}

/// `op_io_write_fd` — write all bytes to a raw descriptor (inherited fd).
#[op2(fast)]
pub(crate) fn op_io_write_fd(
    fd: i32,
    #[buffer] data: &[u8],
) -> Result<u32, io::Error> {
    rt_io::write_fd(fd, data).map(|n| n as u32)
}

/// `op_io_close_fd` — close a raw descriptor.
#[op2(fast)]
pub(crate) fn op_io_close_fd(fd: i32) -> Result<(), io::Error> {
    rt_io::close_fd(fd)
}

/// `op_io_dup_fd` — duplicate a raw descriptor with close-on-exec.
#[op2(fast)]
pub(crate) fn op_io_dup_fd(fd: i32) -> Result<i32, io::Error> {
    rt_io::dup_fd(fd)
}

pub(crate) fn fd_op_unsupported(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "rt:io: {name} is a raw-fd op; JS never sees an fd (contracts.md §3). \
             Use readFile/writeFile/stat or fileSignal instead."
        ),
    )
}

/// `op_io_open` — raw `openat(2)`. Intentionally not exposed to JS (no raw fds).
#[op2(fast)]
pub(crate) fn op_io_open(#[string] _path: String) -> Result<u32, io::Error> {
    Err(fd_op_unsupported("open"))
}

/// `op_io_read` — raw `pread(2)`. Intentionally not exposed to JS.
#[op2(fast)]
pub(crate) fn op_io_read(_fd: i32, _len: u32, _offset: f64) -> Result<(), io::Error> {
    Err(fd_op_unsupported("read"))
}

/// `op_io_write` — raw `pwrite(2)`. Intentionally not exposed to JS.
#[op2(fast)]
pub(crate) fn op_io_write(_fd: i32, #[buffer] _data: &[u8]) -> Result<(), io::Error> {
    Err(fd_op_unsupported("write"))
}
