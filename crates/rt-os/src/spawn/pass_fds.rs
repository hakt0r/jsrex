use std::io;
use std::os::unix::io::RawFd;

/// Duplicate each inherited fd to a private high temp fd in this process and add
/// actions mapping temp -> `3 + index`, clearing CLOEXEC on the target. Returns
/// the parent temp fds to close after `posix_spawn`.
pub(super) fn add_pass_fds(
    actions: &mut libc::posix_spawn_file_actions_t,
    fds: &[RawFd],
) -> io::Result<Vec<RawFd>> {
    if fds.is_empty() {
        return Ok(Vec::new());
    }
    let min_temp = 3 + fds.len() as libc::c_int;
    let mut temps = Vec::with_capacity(fds.len());
    for (index, &source) in fds.iter().enumerate() {
        if source < 0 {
            close_temps(&temps);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:process: inherited fd must be non-negative",
            ));
        }
        // SAFETY: `source` is a live descriptor; `F_DUPFD_CLOEXEC` returns a new
        // descriptor at or above `min_temp`.
        let temp = unsafe { libc::fcntl(source, libc::F_DUPFD_CLOEXEC, min_temp) };
        if temp < 0 {
            let error = io::Error::last_os_error();
            close_temps(&temps);
            return Err(error);
        }
        temps.push(temp);
        let target = 3 + index as libc::c_int;
        // SAFETY: `actions` is initialized; dup2 clears CLOEXEC on the target.
        let rc = unsafe { libc::posix_spawn_file_actions_adddup2(actions, temp, target) };
        if rc != 0 {
            close_temps(&temps);
            return Err(io::Error::from_raw_os_error(rc));
        }
        // SAFETY: `actions` is initialized; the temp copy closes before exec.
        let rc = unsafe { libc::posix_spawn_file_actions_addclose(actions, temp) };
        if rc != 0 {
            close_temps(&temps);
            return Err(io::Error::from_raw_os_error(rc));
        }
    }
    Ok(temps)
}

pub(super) fn close_temps(fds: &[RawFd]) {
    for &fd in fds {
        // SAFETY: each temp fd was created by `add_pass_fds` and closed once.
        unsafe { libc::close(fd) };
    }
}
