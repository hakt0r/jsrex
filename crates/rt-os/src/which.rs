//! Executable lookup for the `rt:os` command surface (`which`, `PATH.cmd`).

use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The first executable named `name` on this process's `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH");
    which_in(name, path.as_deref())
}

/// [`which`] against an explicit `PATH` value.
///
/// A `name` containing `/` is checked directly. Empty `PATH` components mean
/// the current directory, matching the shell.
pub fn which_in(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let direct = Path::new(name);
    if name.contains('/') {
        return is_executable(direct).then(|| direct.to_path_buf());
    }
    let path = path?;
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let regular = std::fs::metadata(path)
        .map(|m| m.is_file())
        .unwrap_or(false);
    regular && access_exec(path)
}

fn access_exec(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated C string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rt-os-which-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Dir(path)
        }

        fn file(&self, name: &str, mode: u32) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_the_first_executable_on_path() {
        let first = Dir::new("first");
        let second = Dir::new("second");
        first.file("tool", 0o644);
        let exe = second.file("tool", 0o755);
        let path = std::env::join_paths([&first.0, &second.0]).unwrap();
        assert_eq!(which_in("tool", Some(&path)), Some(exe));
    }

    #[test]
    fn skips_non_executables_and_missing_names() {
        let dir = Dir::new("modes");
        dir.file("data", 0o644);
        let path = std::env::join_paths([&dir.0]).unwrap();
        assert_eq!(which_in("data", Some(&path)), None);
        assert_eq!(which_in("absent", Some(&path)), None);
    }

    #[test]
    fn a_name_with_a_slash_is_checked_directly() {
        let dir = Dir::new("direct");
        let exe = dir.file("run", 0o755);
        assert_eq!(which_in(&exe.to_string_lossy(), None), Some(exe));
    }
}
