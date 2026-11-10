//! Blocking filesystem and environment control operations.
//!
//! These are one-shot control-plane calls, not hot-path payloads, so they use
//! `std::fs` and the zero-copy result path does not apply.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Create a directory and all missing parents.
pub fn mkdir_all(path: &str) -> io::Result<()> {
    std::fs::create_dir_all(Path::new(path))
}

/// Rename or move `from` to `to`.
pub fn rename(from: &str, to: &str) -> io::Result<()> {
    std::fs::rename(Path::new(from), Path::new(to))
}

/// Append bytes to `path`, creating it when missing.
///
/// Used by the upload spooler: each request-body chunk is appended as it
/// arrives, so a large segment never has to exist as one JS buffer.
pub fn append_file(path: &str, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Path::new(path))?;
    file.write_all(data)
}

/// Remove a file, symlink, or directory.
///
/// With `recursive`, removes a directory tree. Without it, an empty directory
/// is removed and a non-empty one is an error. Symlinks are never followed.
pub fn remove(path: &str, recursive: bool) -> io::Result<()> {
    let path = Path::new(path);
    if recursive {
        return std::fs::remove_dir_all(path);
    }
    if std::fs::symlink_metadata(path)?.is_dir() {
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Set the permission bits of `path` (for example `0o600` on a private key).
pub fn chmod(path: &str, mode: u32) -> io::Result<()> {
    std::fs::set_permissions(Path::new(path), std::fs::Permissions::from_mode(mode))
}

/// Read an environment variable as a UTF-8 string.
pub fn env_value(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("jsrex-{}-{label}-{unique}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn mkdir_all_is_idempotent() {
        let dir = temp_dir("mkdir");
        let leaf = dir.join("nested/leaf");
        mkdir_all(leaf.to_str().unwrap()).unwrap();
        mkdir_all(leaf.to_str().unwrap()).unwrap();
        assert!(leaf.is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rename_moves_a_file() {
        let dir = temp_dir("rename");
        mkdir_all(dir.to_str().unwrap()).unwrap();
        let from = dir.join("from");
        let to = dir.join("to");
        std::fs::write(&from, b"payload").unwrap();
        rename(from.to_str().unwrap(), to.to_str().unwrap()).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"payload");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remove_non_recursive_handles_files_and_empty_dirs() {
        let dir = temp_dir("remove-flat");
        let nested = dir.join("nested/inner");
        mkdir_all(nested.to_str().unwrap()).unwrap();
        let file = dir.join("file");
        std::fs::write(&file, b"x").unwrap();
        remove(file.to_str().unwrap(), false).unwrap();
        assert!(!file.exists());
        assert!(remove(dir.to_str().unwrap(), false).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn remove_recursive_removes_a_tree() {
        let dir = temp_dir("remove-tree");
        let leaf = dir.join("a/b/c");
        mkdir_all(leaf.to_str().unwrap()).unwrap();
        std::fs::write(leaf.join("file"), b"x").unwrap();
        remove(dir.to_str().unwrap(), true).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn append_file_creates_and_appends_in_order() {
        let dir = temp_dir("append");
        mkdir_all(dir.to_str().unwrap()).unwrap();
        let file = dir.join("spool");
        let path = file.to_str().unwrap();
        append_file(path, b"one").unwrap();
        append_file(path, b"-two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"one-two");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn chmod_sets_permission_bits() {
        let dir = temp_dir("chmod");
        mkdir_all(dir.to_str().unwrap()).unwrap();
        let file = dir.join("secret");
        std::fs::write(&file, b"x").unwrap();
        chmod(file.to_str().unwrap(), 0o600).unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn env_value_reads_a_set_variable() {
        std::env::set_var("JSREX_CONTROL_TEST_ENV", "hello");
        assert_eq!(
            env_value("JSREX_CONTROL_TEST_ENV").as_deref(),
            Some("hello")
        );
        assert_eq!(env_value("JSREX_CONTROL_TEST_ENV_MISSING"), None);
    }
}
