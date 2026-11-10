//! Directory listing.
//!
//! The frozen ring op set has no `getdents(2)` op (`IORING_OP_GETDENTS` landed
//! only on Linux 6.11 and is not part of `contracts.md` §2), so listing falls
//! back to `std::fs`. This is a blocking call; it is kept out of the per-event
//! path and used for one-shot directory reads.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The kind of a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    File,
    Dir,
    Symlink,
    Other,
}

impl From<std::fs::FileType> for FileType {
    fn from(ft: std::fs::FileType) -> Self {
        if ft.is_dir() {
            FileType::Dir
        } else if ft.is_file() {
            FileType::File
        } else if ft.is_symlink() {
            FileType::Symlink
        } else {
            FileType::Other
        }
    }
}

/// One directory entry. `name` is the final component; `path` is `dir/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: OsString,
    pub path: PathBuf,
    /// `None` if the entry vanished or its type could not be read.
    pub file_type: Option<FileType>,
}

/// List `path`, sorted by name.
///
/// Blocking (see the module docs). Returns `Err` if `path` is not a readable
/// directory.
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<Vec<DirEntry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        // `DirEntry::file_type` uses `d_type` where available, avoiding an
        // extra `stat` per entry.
        let file_type = entry.file_type().ok().map(FileType::from);
        entries.push(DirEntry {
            name: entry.file_name(),
            path: entry.path(),
            file_type,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}
