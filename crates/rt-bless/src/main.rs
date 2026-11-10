//! `jsrex-bless` — a setuid-root helper for one narrow job.
//!
//! `jsrex dev bless` needs `cap_net_bind_service` on a binary the user just
//! rebuilt. Running sudo for that is friction; running a general setuid wrapper
//! would be reckless. This helper accepts exactly one verb and one capability,
//! and refuses anything that is not the caller's own copy of a file named
//! `jsrex`:
//!
//! - caller's real uid must own the file (root may bless any file);
//! - the target must be a regular file, not a symlink;
//! - it must not be group- or world-writable;
//! - the only capability is `cap_net_bind_service`.
//!
//! The capability is written with `fsetxattr(security.capability)` on an
//! `O_NOFOLLOW` fd. There is no path for setcap to re-resolve and no child
//! process, so a rename/symlink swap cannot change the inode.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::raw::c_void;
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::path::{Path, PathBuf};

const CAP_NET_BIND_SERVICE: u32 = 10;
const VFS_CAP_REVISION_2: u32 = 0x0200_0000;
const VFS_CAP_FLAGS_EFFECTIVE: u32 = 0x0000_0001;
const XATTR: &str = "security.capability";

#[repr(C)]
struct CapData {
    permitted: u32,
    inheritable: u32,
}

#[repr(C)]
struct VfsCapData {
    magic_etc: u32,
    data: [CapData; 2],
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(message) = run(&args) {
        eprintln!("jsrex-bless: {message}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 {
        return Err("not setuid root; run `jsrex task install-bless` as your user".into());
    }
    let request = Request::parse(args)?;
    let file = open_target(&request.path)?;
    match request.verb {
        Verb::Add => set_capability(file.as_raw_fd()).map_err(|error| {
            format!("cannot set {XATTR} on {}: {error}", request.path.display())
        })?,
        Verb::Remove => remove_capability(file.as_raw_fd()).map_err(|error| {
            format!(
                "cannot remove {XATTR} from {}: {error}",
                request.path.display()
            )
        })?,
    }
    println!("{} {}", request.path.display(), request.verb.describe());
    Ok(())
}

fn set_capability(fd: RawFd) -> io::Result<()> {
    let data = VfsCapData {
        magic_etc: (VFS_CAP_REVISION_2 | VFS_CAP_FLAGS_EFFECTIVE).to_le(),
        data: [
            CapData {
                permitted: (1u32 << CAP_NET_BIND_SERVICE).to_le(),
                inheritable: 0,
            },
            CapData {
                permitted: 0,
                inheritable: 0,
            },
        ],
    };
    let name = CString::new(XATTR).map_err(|_| io::Error::other("bad xattr name"))?;
    let result = unsafe {
        libc::fsetxattr(
            fd,
            name.as_ptr(),
            &data as *const _ as *const c_void,
            size_of::<VfsCapData>(),
            0,
        )
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn remove_capability(fd: RawFd) -> io::Result<()> {
    let name = CString::new(XATTR).map_err(|_| io::Error::other("bad xattr name"))?;
    let result = unsafe { libc::fremovexattr(fd, name.as_ptr()) };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENODATA) {
        return Ok(());
    }
    Err(error)
}

#[derive(Clone, Copy)]
enum Verb {
    Add,
    Remove,
}

impl Verb {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "add" => Some(Self::Add),
            "remove" => Some(Self::Remove),
            _ => None,
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Add => "blessed",
            Self::Remove => "unblessed",
        }
    }
}

struct Request {
    verb: Verb,
    path: PathBuf,
}

impl Request {
    fn parse(args: &[String]) -> Result<Self, String> {
        let [verb, path] = args else {
            return Err("usage: jsrex-bless add|remove <path>".into());
        };
        let verb = Verb::parse(verb).ok_or("unknown verb (add or remove)")?;
        if path.contains('\0') {
            return Err("invalid path".into());
        }
        Ok(Self {
            verb,
            path: PathBuf::from(path),
        })
    }
}

fn open_target(raw: &Path) -> Result<File, String> {
    let name = raw
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the target must name a file")?;
    if name != "jsrex" {
        return Err("the target must be named `jsrex`".into());
    }
    let cpath =
        CString::new(raw.as_os_str().as_encoded_bytes()).map_err(|_| "invalid path".to_string())?;
    let fd = unsafe {
        libc::open(
            cpath.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(format!(
            "cannot open {}: {}",
            raw.display(),
            io::Error::last_os_error()
        ));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file
        .metadata()
        .map_err(|error| format!("cannot stat {}: {error}", raw.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", raw.display()));
    }
    let real = unsafe { libc::getuid() };
    if real != 0 && meta.uid() != real {
        return Err("the target is not owned by the caller".into());
    }
    if meta.mode() & 0o022 != 0 {
        return Err("the target is group- or world-writable".into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "jsrex-bless-{}-{label}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    fn file(dir: &Path, name: &str, mode: u32) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"binary").expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        path
    }

    #[test]
    fn parses_only_the_two_verbs() {
        assert!(Verb::parse("add").is_some());
        assert!(Verb::parse("remove").is_some());
        assert!(Verb::parse("chmod").is_none());
    }

    #[test]
    fn accepts_a_private_jsrex_file() {
        let dir = temp_dir("ok");
        let path = file(&dir, "jsrex", 0o755);
        let opened = open_target(&path).expect("accepted");
        drop(opened);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn rejects_another_name() {
        let dir = temp_dir("name");
        let path = file(&dir, "other", 0o755);
        assert!(open_target(&path).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn rejects_a_symlink() {
        let dir = temp_dir("link");
        let real = file(&dir, "real", 0o755);
        let link = dir.join("jsrex");
        symlink(&real, &link).expect("symlink");
        assert!(open_target(&link).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn rejects_a_group_writable_file() {
        let dir = temp_dir("mode");
        let path = file(&dir, "jsrex", 0o775);
        assert!(open_target(&path).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn encodes_the_bind_capability() {
        let data = VfsCapData {
            magic_etc: (VFS_CAP_REVISION_2 | VFS_CAP_FLAGS_EFFECTIVE).to_le(),
            data: [
                CapData {
                    permitted: (1u32 << CAP_NET_BIND_SERVICE).to_le(),
                    inheritable: 0,
                },
                CapData {
                    permitted: 0,
                    inheritable: 0,
                },
            ],
        };
        assert_eq!(size_of::<VfsCapData>(), 20);
        assert_eq!(data.data[0].permitted, 1 << 10);
        assert_eq!(data.magic_etc, 0x0200_0001);
    }
}
