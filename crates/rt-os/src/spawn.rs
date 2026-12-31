//! `spawn` — the `posix_spawn` seam behind `rt:process` (Track F).
//!
//! The runtime is multithreaded (the ring, the `pidfd` waiter), so a raw
//! `fork`+`exec` is the wrong tool: between `fork` and `exec` only
//! async-signal-safe calls are permitted, and glibc's `fork` handlers make that
//! hard to guarantee. `posix_spawn(3)` performs the same work through
//! `clone`/`vfork` and is the supported way to launch a child from here.

use std::ffi::{CString, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::io::RawFd;

/// How one standard stream (stdin/stdout/stderr) is wired to the child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stdio {
    /// A pipe shared between parent and child.
    Piped,
    /// The child reads/writes `/dev/null`.
    Null,
    /// The child inherits the parent's own descriptor.
    Inherit,
}

impl Stdio {
    /// Parse the JS spelling (`'piped' | 'null' | 'inherit'`).
    pub fn parse(s: &str) -> io::Result<Self> {
        match s {
            "piped" => Ok(Stdio::Piped),
            "null" => Ok(Stdio::Null),
            "inherit" => Ok(Stdio::Inherit),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt:process: unknown stdio mode {other:?}"),
            )),
        }
    }
}

/// A process to launch.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    /// `KEY=VALUE` overrides layered onto (or, with `clear_env`, replacing) the
    /// parent environment.
    pub env: Vec<(String, String)>,
    pub clear_env: bool,
    /// Drop to this uid before exec. Requires `CAP_SETUID` and `CAP_SETGID`
    /// (in practice, running as root); the child goes through `setpriv`, which
    /// also initialises the supplementary groups. `uid` and `gid` are set
    /// together or not at all.
    pub uid: Option<u32>,
    /// Drop to this gid before exec. See [`SpawnSpec::uid`].
    pub gid: Option<u32>,
    pub stdin: Stdio,
    pub stdout: Stdio,
    pub stderr: Stdio,
    /// Fds mapped to child descriptors `3..3 + len` (socket activation).
    pub pass_fds: Vec<RawFd>,
}

impl SpawnSpec {
    /// A spec for `program` with the runtime's defaults: stdin inherited,
    /// stdout/stderr piped.
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            clear_env: false,
            uid: None,
            gid: None,
            stdin: Stdio::Inherit,
            stdout: Stdio::Piped,
            stderr: Stdio::Piped,
            pass_fds: Vec::new(),
        }
    }
}

/// The parent-side ends of a spawned child's pipes. `None` means the parent
/// holds no end (the stream was `inherit`/`null`, or the end is in a reader).
/// Every live end is closed on drop.
#[derive(Debug)]
pub struct Spawned {
    pub pid: i32,
    pub stdin: Option<RawFd>,
    pub stdout: Option<RawFd>,
    pub stderr: Option<RawFd>,
}

impl Spawned {
    /// Take the parent's stdin write end; the child sees EOF when it is closed.
    pub fn take_stdin(&mut self) -> Option<RawFd> {
        self.stdin.take()
    }

    /// Take the parent's stdout read end.
    pub fn take_stdout(&mut self) -> Option<RawFd> {
        self.stdout.take()
    }

    /// Take the parent's stderr read end.
    pub fn take_stderr(&mut self) -> Option<RawFd> {
        self.stderr.take()
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        for fd in [self.stdin, self.stdout, self.stderr].into_iter().flatten() {
            // SAFETY: each fd is a pipe end owned by this `Spawned`, closed once.
            unsafe { libc::close(fd) };
        }
    }
}

/// Launch `spec`, returning the child's pid and the parent's pipe ends.
pub fn spawn(spec: &SpawnSpec) -> io::Result<Spawned> {
    let (program, command_args) = command_of(spec)?;
    let argv = argv(&command_args)?;
    let envp = envp(spec)?;
    let program = CString::new(program.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "program contains NUL"))?;

    let (actions, parent, child, temps) = Actions::build(spec)?;
    let attr = Attr::build()?;

    let mut pid: libc::pid_t = 0;
    // SAFETY: `program`/`argv`/`envp` are NUL-terminated C arrays that outlive
    // the call, and both spawn objects are validly initialized.
    let rc = unsafe {
        libc::posix_spawnp(
            &mut pid,
            program.as_ptr(),
            &actions.0,
            &attr.0,
            argv.as_ptr(),
            envp.as_ptr(),
        )
    };
    drop(actions);
    drop(attr);
    pass_fds::close_temps(&temps);
    if rc != 0 {
        close_all(&parent);
        close_all(&child);
        return Err(io::Error::from_raw_os_error(rc));
    }

    // The child owns the `child` ends now (dup2'd to 0/1/2); the parent keeps
    // only the `parent` ends, so EOF propagates when a side closes.
    for fd in child.into_iter().flatten() {
        // SAFETY: the child end was dup2'd in the child; our copy is unused.
        unsafe { libc::close(fd) };
    }
    Ok(Spawned {
        pid: pid as i32,
        stdin: parent[0],
        stdout: parent[1],
        stderr: parent[2],
    })
}

/// A `posix_spawn_file_actions_t` that destroys itself on drop.
struct Actions(libc::posix_spawn_file_actions_t);

impl Actions {
    /// Build the file actions for `spec`, returning the actions plus the
    /// parent-held ends (`[stdin, stdout, stderr]`) and the child ends to close
    /// after the spawn.
    #[allow(clippy::type_complexity)]
    fn build(
        spec: &SpawnSpec,
    ) -> io::Result<(Self, [Option<RawFd>; 3], [Option<RawFd>; 3], Vec<RawFd>)> {
        // SAFETY: zeroed then initialized by `init`, destroyed on drop.
        let mut actions: libc::posix_spawn_file_actions_t = unsafe { std::mem::zeroed() };
        if unsafe { libc::posix_spawn_file_actions_init(&mut actions) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut me = Actions(actions);
        let mut parent = [None; 3];
        let mut child = [None; 3];
        let streams = [
            (0, spec.stdin, libc::O_RDONLY),
            (1, spec.stdout, libc::O_WRONLY),
            (2, spec.stderr, libc::O_WRONLY),
        ];
        let wired = streams
            .into_iter()
            .try_for_each(|(target, mode, flags)| {
                me.wire(
                    target,
                    mode,
                    flags,
                    target as usize,
                    &mut parent,
                    &mut child,
                )
            })
            .and_then(|()| me.chdir(spec.cwd.as_deref()))
            .and_then(|()| pass_fds::add_pass_fds(&mut me.0, &spec.pass_fds));
        let temps = match wired {
            Ok(temps) => temps,
            Err(e) => {
                close_all(&parent);
                close_all(&child);
                return Err(e);
            }
        };
        Ok((me, parent, child, temps))
    }

    /// Wire one standard stream. `target` is 0/1/2 and also the slot index.
    fn wire(
        &mut self,
        target: i32,
        mode: Stdio,
        open_flags: i32,
        slot: usize,
        parent: &mut [Option<RawFd>; 3],
        child: &mut [Option<RawFd>; 3],
    ) -> io::Result<()> {
        match mode {
            Stdio::Inherit => Ok(()),
            Stdio::Null => self.addopen(target, open_flags),
            Stdio::Piped => self.dup_pipe(target, slot, parent, child),
        }
    }

    fn dup_pipe(
        &mut self,
        target: i32,
        slot: usize,
        parent: &mut [Option<RawFd>; 3],
        child: &mut [Option<RawFd>; 3],
    ) -> io::Result<()> {
        let (read, write) = pipe()?;
        let (child_end, parent_end) = if target == 0 {
            (read, write)
        } else {
            (write, read)
        };
        // SAFETY: valid actions; dup2 clears CLOEXEC on the target.
        let rc = unsafe { libc::posix_spawn_file_actions_adddup2(&mut self.0, child_end, target) };
        if rc != 0 {
            close2(read, write);
            return Err(io::Error::from_raw_os_error(rc));
        }
        // SAFETY: valid actions; the child's spare end closes before exec.
        let rc = unsafe { libc::posix_spawn_file_actions_addclose(&mut self.0, child_end) };
        if rc != 0 {
            close2(read, write);
            return Err(io::Error::from_raw_os_error(rc));
        }
        parent[slot] = Some(parent_end);
        child[slot] = Some(child_end);
        Ok(())
    }

    fn addopen(&mut self, target: i32, open_flags: i32) -> io::Result<()> {
        let devnull = cstr(b"/dev/null")?;
        // SAFETY: valid actions, a NUL-terminated path, and `mode` is 0.
        let rc = unsafe {
            libc::posix_spawn_file_actions_addopen(
                &mut self.0,
                target,
                devnull.as_ptr(),
                open_flags,
                0,
            )
        };
        check(rc)
    }

    fn chdir(&mut self, cwd: Option<&str>) -> io::Result<()> {
        let Some(cwd) = cwd else { return Ok(()) };
        let cpath = CString::new(cwd.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cwd contains NUL"))?;
        // SAFETY: valid actions and a NUL-terminated path.
        let rc = unsafe { libc::posix_spawn_file_actions_addchdir_np(&mut self.0, cpath.as_ptr()) };
        check(rc)
    }
}

impl Drop for Actions {
    fn drop(&mut self) {
        // SAFETY: initialized by `build`; destroyed exactly once here.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

/// A `posix_spawnattr_t` that destroys itself on drop.
struct Attr(libc::posix_spawnattr_t);

impl Attr {
    fn build() -> io::Result<Self> {
        // SAFETY: zeroed then initialized by `init`, destroyed on drop.
        let mut attr: libc::posix_spawnattr_t = unsafe { std::mem::zeroed() };
        if unsafe { libc::posix_spawnattr_init(&mut attr) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut me = Attr(attr);
        // The runtime blocks signals (for `onSignal`) and installs dispositions;
        // POSIX children inherit both unless the spawn attributes reset them, so
        // every child starts with an empty mask and default dispositions.
        // SAFETY: both `sigset_t`s are fully initialized.
        let mut empty: libc::sigset_t = unsafe { std::mem::zeroed() };
        let mut all: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigemptyset(&mut empty);
            libc::sigfillset(&mut all);
        }
        // SAFETY: valid attr and sets.
        let rc = unsafe {
            libc::posix_spawnattr_setsigmask(&mut me.0, &empty);
            libc::posix_spawnattr_setsigdefault(&mut me.0, &all);
            libc::posix_spawnattr_setflags(
                &mut me.0,
                (libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF) as libc::c_short,
            )
        };
        check(rc)?;
        Ok(me)
    }
}

impl Drop for Attr {
    fn drop(&mut self) {
        // SAFETY: initialized by `build`; destroyed exactly once here.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

fn argv(command_args: &[String]) -> io::Result<Vec<*mut libc::c_char>> {
    let mut out = Vec::with_capacity(command_args.len() + 1);
    for arg in command_args {
        let c = CString::new(arg.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "argument contains NUL"))?;
        out.push(c.into_raw());
    }
    out.push(std::ptr::null_mut());
    Ok(out)
}

/// The program to `posix_spawn` and the argument list it receives.
///
/// Dropping privileges is the one thing `posix_spawn` cannot express: POSIX
/// defines `POSIX_SPAWN_RESETIDS` (effective → real) and nothing for an
/// arbitrary uid. The alternative, `fork` + `setuid`, is what this module
/// deliberately avoids in a multithreaded process. `setpriv` from util-linux
/// performs the drop and `exec`s, in the same pid, so `posix_spawn` still owns
/// the launch and the pidfd still tracks the real program.
fn command_of(spec: &SpawnSpec) -> io::Result<(String, Vec<String>)> {
    match (spec.uid, spec.gid) {
        (None, None) => Ok((spec.program.clone(), arguments(spec))),
        (Some(uid), Some(gid)) => setpriv_command(spec, uid, gid),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "uid and gid must be set together",
        )),
    }
}

fn arguments(spec: &SpawnSpec) -> Vec<String> {
    std::iter::once(spec.program.clone())
        .chain(spec.args.iter().cloned())
        .collect()
}










#[cfg(test)]
mod tests;

mod pass_fds;
mod setpriv_command;
pub(crate) use setpriv_command::*;
