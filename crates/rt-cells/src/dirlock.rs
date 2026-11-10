use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::io::AsRawFd;
use std::path::Path;

const LOCK_FILE: &str = "LOCK";

pub(crate) struct DirLock {
    _file: File,
}

impl std::fmt::Debug for DirLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirLock").finish_non_exhaustive()
    }
}

impl DirLock {
    pub(crate) fn acquire(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(LOCK_FILE))?;
        lock(&file)?;
        write_owner(&mut file)?;
        Ok(Self { _file: file })
    }
}

fn lock(file: &File) -> io::Result<()> {
    // SAFETY: `file` keeps its descriptor open for the duration of the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::WouldBlock {
            return Err(locked(owner_pid(file)));
        }
        return Err(error);
    }
    Ok(())
}

fn write_owner(file: &mut File) -> io::Result<()> {
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(std::process::id().to_string().as_bytes())
}

fn owner_pid(file: &File) -> String {
    let mut bytes = Vec::new();
    let mut handle = file;
    let read = handle
        .seek(SeekFrom::Start(0))
        .and_then(|_| handle.read_to_end(&mut bytes));
    match read {
        Ok(_) => trimmed(&String::from_utf8(bytes).unwrap_or_default()),
        Err(_) => "unknown".to_string(),
    }
}

fn trimmed(pid: &str) -> String {
    match pid.trim() {
        "" => "unknown".to_string(),
        value => value.to_string(),
    }
}

fn locked(pid: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt-cells: cell directory is locked by pid {pid}{}", holder(pid.as_str())),
    )
}

/// `flock` is released by the kernel when a process dies, so reaching here means a live process holds the
/// lock. Naming it saves the operator a `ps`; a stale stamp from a dead pid gets no hint.
fn holder(pid: &str) -> String {
    let Some(command) = running(pid) else {
        return String::new();
    };
    format!(" ({command}); stop it or point this run at another cell directory")
}

fn running(pid: &str) -> Option<String> {
    let pid: i32 = pid.parse().ok()?;
    // SAFETY: `kill` with signal 0 checks for existence without delivering anything.
    if unsafe { libc::kill(pid, 0) } == -1 {
        return None;
    }
    let command = std::fs::read_to_string(format!("/proc/{pid}/cmdline")).ok()?;
    let line = command
        .split('\0')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!line.is_empty()).then(|| shorten(line))
}

fn shorten(command: String) -> String {
    const LIMIT: usize = 120;
    if command.len() <= LIMIT {
        return command;
    }
    let cut = command
        .char_indices()
        .take_while(|(index, _)| *index < LIMIT)
        .last()
        .map(|(index, _)| index)
        .unwrap_or(0);
    format!("{}...", &command[..cut])
}
