use std::os::unix::io::RawFd;

use rt_ring::{BufRef, Completion, FdRef, Op};
use rt_signals::Signals;

use super::{close_fd, FileSignal, Reload, FILE_SLOT};

/// Start a reload if one is wanted and none is running.
pub(super) fn start_reload(fs: &mut FileSignal) {
    if fs.closed || !fs.dirty || !matches!(fs.reload, Reload::Idle) {
        return;
    }
    let Ok(op) = fs.reactor.submit(open_at(fs)) else {
        return;
    };
    fs.reload_events = fs.events;
    fs.reload = Reload::Opening(op);
}

fn open_at(fs: &FileSignal) -> Op {
    Op::OpenAt {
        dirfd: libc::AT_FDCWD,
        path: fs.cpath.clone(),
        flags: libc::O_RDONLY | libc::O_CLOEXEC,
        mode: 0,
    }
}

/// Called once a reload cycle finishes (success or failure). Recomputes
/// `dirty` from events seen *during* the cycle, so an event that raced the
/// reload triggers another pass.
fn finish_reload(fs: &mut FileSignal) {
    fs.reload = Reload::Idle;
    fs.dirty = fs.events != fs.reload_events;
}

/// Release the ref currently in the cell (if any) and store `new`.
fn publish(fs: &FileSignal, signals: &mut Signals, new: Option<BufRef>) {
    if let Some(old) = fs.contents(signals) {
        if Some(old) != new {
            fs.reactor.release(old);
        }
    }
    signals.set(fs.cell, new);
}

pub(super) fn on_open_completion(fs: &mut FileSignal, c: &Completion, signals: &mut Signals) {
    if c.result < 0 {
        fail_reload(fs, signals);
        return;
    }
    begin_read(fs, c.result, signals);
}

fn begin_read(fs: &mut FileSignal, fd: RawFd, signals: &mut Signals) {
    let slot = fs.content_slot;
    let read = fs
        .reactor
        .submit_read_into(FdRef::raw(fd), fs.arena, slot, FILE_SLOT as u32, 0);
    match read {
        Ok(op) => fs.reload = Reload::Reading { fd, op, slot },
        Err(_) => {
            close_fd(fd);
            fail_reload(fs, signals);
        }
    }
}

pub(super) fn on_read_completion(
    fs: &mut FileSignal,
    c: &Completion,
    fd: RawFd,
    slot: u32,
    signals: &mut Signals,
) {
    close_fd(fd);
    if c.result < 0 {
        fail_reload(fs, signals);
        return;
    }
    fs.content_slot = (slot + 1) % 2;
    let new = fs.reactor.take_refs(c.op).into_iter().next();
    publish(fs, signals, new);
    finish_reload(fs);
}

fn fail_reload(fs: &mut FileSignal, signals: &mut Signals) {
    finish_reload(fs);
    publish(fs, signals, None);
}
