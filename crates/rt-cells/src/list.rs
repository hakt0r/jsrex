use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::id::CellId;
use crate::lease::Lease;
use crate::legacy;
use crate::options::OpenOptions;
use crate::stat::{self, EngineKind};

const TRASH: &str = ".trash";

#[derive(Clone, Debug)]
pub struct CellEntry {
    pub class: String,
    pub id: String,
    pub class_dir: String,
    pub id_dir: String,
    pub engine: EngineKind,
    pub dir: PathBuf,
    pub size: u64,
    pub modified: u64,
    pub seq: Option<u64>,
    pub cv: Option<u64>,
    pub epoch: Option<u64>,
    pub open_handles: u32,
    pub locked_by: Option<u32>,
    pub owner: Option<Lease>,
    pub quarantined: Option<u64>,
    pub poisoned: Option<String>,
    pub legacy: bool,
}

pub fn list(options: &OpenOptions) -> io::Result<Vec<CellEntry>> {
    let root = options.state_root()?;
    let classes = match fs::read_dir(root.join("cells")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut out = Vec::new();
    for class in classes.flatten() {
        if class.file_name() == TRASH || !is_dir(&class.path()) {
            continue;
        }
        let Some(class_name) = unsanitize(&class.file_name().to_string_lossy()) else {
            continue;
        };
        let ids = match fs::read_dir(class.path()) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for id in ids.flatten() {
            if !is_dir(&id.path()) {
                continue;
            }
            let Some(id_name) = unsanitize(&id.file_name().to_string_lossy()) else {
                continue;
            };
            let cell_id = CellId::new(class_name.clone(), id_name.clone());
            if let Some(found) = stat::stat(&cell_id, options)? {
                out.push(entry_of(found, &class_name, &id_name));
            }
        }
    }
    out.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(out)
}

fn entry_of(found: stat::CellStat, class: &str, id: &str) -> CellEntry {
    let dir = found.dir.clone().unwrap_or_default();
    CellEntry {
        class: class.to_string(),
        id: id.to_string(),
        class_dir: crate::id::sanitize(class),
        id_dir: crate::id::sanitize(id),
        engine: found.engine,
        modified: modified_ms(&dir),
        legacy: dir.join(legacy::LOG_FILE).exists(),
        dir,
        size: found.size,
        seq: found.seq,
        cv: found.cv,
        epoch: found.epoch,
        open_handles: found.open_handles,
        locked_by: found.locked_by,
        owner: found.owner,
        quarantined: found.quarantined,
        poisoned: found.poisoned,
    }
}

fn modified_ms(dir: &Path) -> u64 {
    dir.metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
}

fn unsanitize(name: &str) -> Option<String> {
    if name == "_" {
        return Some(String::new());
    }
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'_' {
            out.push(bytes[index]);
            index += 1;
            continue;
        }
        let high = nibble(*bytes.get(index + 1)?)?;
        let low = nibble(*bytes.get(index + 2)?)?;
        out.push(high << 4 | low);
        index += 3;
    }
    String::from_utf8(out).ok()
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
