use std::io;

use rt_ring::FdRef;

use crate::inotify;

use super::{FileSignal, DIR_MASK, EVENT_BUF, EVENT_SLOT, FILE_MASK};

/// (Re)arm the file and directory watches where possible.
pub(super) fn arm_watches(fs: &mut FileSignal) {
    if fs.closed {
        return;
    }
    arm_file(fs);
    arm_dir(fs);
}

fn arm_file(fs: &mut FileSignal) {
    if fs.file_wd.is_some() {
        return;
    }
    if let Ok(wd) = inotify::add_watch(fs.fd, &fs.cpath, FILE_MASK) {
        fs.file_wd = Some(wd);
    }
}

fn arm_dir(fs: &mut FileSignal) {
    if fs.dir_wd.is_some() {
        return;
    }
    if let Some(dc) = &fs.dir_cpath {
        if let Ok(wd) = inotify::add_watch(fs.fd, dc, DIR_MASK) {
            fs.dir_wd = Some(wd);
        }
    }
}

/// Arm the ring read on the inotify fd into the event slot, if not armed.
pub(super) fn arm_watch_read(fs: &mut FileSignal) -> io::Result<()> {
    if fs.watch.is_some() || fs.closed {
        return Ok(());
    }
    let id = fs.reactor.submit_read_into(
        FdRef::raw(fs.fd),
        fs.arena,
        EVENT_SLOT,
        EVENT_BUF as u32,
        0,
    )?;
    fs.watch = Some(id);
    Ok(())
}
