use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::id::CellId;
use crate::options::OpenOptions;
use crate::stat::{self, dir_size};

const TRASH: &str = ".trash";
const CELL: &str = "cell";
const META: &str = "meta";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    pub token: String,
    pub class: String,
    pub id: String,
    pub at: u64,
    pub dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub class: String,
    pub id: String,
    pub dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    pub token: String,
    pub class: String,
    pub id: String,
    pub at: u64,
    pub size: u64,
}

pub fn destroy(id: &CellId, options: &OpenOptions) -> io::Result<Trashed> {
    let root = options.state_root()?;
    let found = stat::stat(id, options)?.ok_or_else(|| not_found(id))?;
    refuse(found.open_handles, found.locked_by)?;
    let source = id.dir(&root);
    check_cell_dir(&source)?;
    let at = millis(SystemTime::now());
    let (token, entry) = allocate(root.join("cells").join(TRASH), at)?;
    fs::write(entry.join(META), encode_meta(&id.class, &id.id, at))?;
    if let Err(error) = fs::rename(&source, entry.join(CELL)) {
        let _ = remove_entry(&entry);
        return Err(error);
    }
    Ok(Trashed {
        token,
        class: id.class.clone(),
        id: id.id.clone(),
        at,
        dir: entry.join(CELL),
    })
}

pub fn restore(token: &str, options: &OpenOptions) -> io::Result<Restored> {
    let root = options.state_root()?;
    parse_token(token).ok_or_else(unknown)?;
    let entry = trash_dir(&root).join(token);
    let (class, id, _) = read_entry(&entry).ok_or_else(unknown)?;
    let cell_id = CellId::new(class, id);
    let target = cell_id.dir(&root);
    if fs::symlink_metadata(&target).is_ok() {
        return Err(already_exists(&cell_id));
    }
    check_cell_dir(&entry.join(CELL))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(entry.join(CELL), &target)?;
    remove_entry(&entry)?;
    Ok(Restored {
        class: cell_id.class,
        id: cell_id.id,
        dir: target,
    })
}

pub fn trash(options: &OpenOptions) -> io::Result<Vec<TrashEntry>> {
    let root = options.state_root()?;
    let entries = match fs::read_dir(trash_dir(&root)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut out: Vec<TrashEntry> = entries
        .flatten()
        .filter_map(|entry| entry_of(&entry.path()))
        .collect();
    out.sort_by(|left, right| key(right).cmp(&key(left)));
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PurgeScope {
    All,
    Before(u64),
    Token(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Purged {
    pub entries: Vec<TrashEntry>,
    pub bytes: u64,
    pub kept: usize,
}

pub fn purge(options: &OpenOptions, scope: PurgeScope) -> io::Result<Purged> {
    let root = options.state_root()?;
    let dir = trash_dir(&root);
    let entries = trash(options)?;
    let chosen = match scope {
        PurgeScope::All => entries,
        PurgeScope::Before(at) => entries.into_iter().filter(|entry| entry.at < at).collect(),
        PurgeScope::Token(token) => {
            parse_token(&token).ok_or_else(unknown)?;
            match entries.into_iter().find(|entry| entry.token == token) {
                Some(entry) => vec![entry],
                None => return Err(unknown()),
            }
        }
    };
    let mut purged = Vec::with_capacity(chosen.len());
    let mut bytes = 0u64;
    for entry in chosen {
        let path = dir.join(&entry.token);
        if !is_cell_dir(&path.join(CELL)) {
            continue;
        }
        fs::remove_dir_all(&path)?;
        bytes = bytes.saturating_add(entry.size);
        purged.push(entry);
    }
    let kept = trash(options).map(|rows| rows.len()).unwrap_or(0);
    Ok(Purged {
        entries: purged,
        bytes,
        kept,
    })
}

fn entry_of(entry: &Path) -> Option<TrashEntry> {
    let token = entry.file_name()?.to_str()?;
    parse_token(token)?;
    let cell = entry.join(CELL);
    if !is_cell_dir(&cell) {
        return None;
    }
    let (class, id, at) = read_entry(entry)?;
    Some(TrashEntry {
        token: token.to_string(),
        class,
        id,
        at,
        size: dir_size(&cell),
    })
}

fn key(entry: &TrashEntry) -> u128 {
    parse_token(&entry.token)
        .map(|(millis, nanos)| u128::from(millis) * 1_000_000_000 + u128::from(nanos))
        .unwrap_or(0)
}

fn refuse(open_handles: u32, locked_by: Option<u32>) -> io::Result<()> {
    if open_handles > 0 {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!("rt-cells: cell has {open_handles} live handles"),
        ));
    }
    match locked_by {
        Some(pid) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!("rt-cells: cell directory is locked by pid {pid}"),
        )),
        None => Ok(()),
    }
}

fn allocate(trash: PathBuf, at: u64) -> io::Result<(String, PathBuf)> {
    fs::create_dir_all(&trash)?;
    let nanos = subsec_nanos(SystemTime::now());
    for bump in 0..1_000_000u64 {
        let token = format!("{at}-{}", nanos + bump);
        let entry = trash.join(&token);
        match fs::create_dir(&entry) {
            Ok(()) => return Ok((token, entry)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "rt-cells: cannot allocate a trash token",
    ))
}

fn encode_meta(class: &str, id: &str, at: u64) -> Vec<u8> {
    format!("{}\n{}\n{at}\n", hex(class.as_bytes()), hex(id.as_bytes())).into_bytes()
}

fn read_entry(entry: &Path) -> Option<(String, String, u64)> {
    let meta = fs::read(entry.join(META)).ok()?;
    let text = String::from_utf8(meta).ok()?;
    let mut fields = text.split('\n');
    let class = unhex(fields.next()?)?;
    let id = unhex(fields.next()?)?;
    let at = fields.next()?.parse::<u64>().ok()?;
    if !fields.all(str::is_empty) {
        return None;
    }
    Some((
        String::from_utf8(class)
            .ok()
            .filter(|value| !value.is_empty())?,
        String::from_utf8(id)
            .ok()
            .filter(|value| !value.is_empty())?,
        at,
    ))
}

fn remove_entry(entry: &Path) -> io::Result<()> {
    match fs::remove_dir_all(entry) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn check_cell_dir(path: &Path) -> io::Result<()> {
    if is_cell_dir(path) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-cells: cell directory {} is missing", path.display()),
    ))
}

fn is_cell_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
}

fn trash_dir(root: &Path) -> PathBuf {
    root.join("cells").join(TRASH)
}

fn parse_token(token: &str) -> Option<(u64, u64)> {
    let (millis, nanos) = token.split_once('-')?;
    if !digits(millis) || !digits(nanos) {
        return None;
    }
    Some((millis.parse().ok()?, nanos.parse().ok()?))
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    text.as_bytes()
        .chunks_exact(2)
        .map(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?))
        .collect()
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn millis(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |duration| {
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    })
}

fn subsec_nanos(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map_or(0, |duration| u64::from(duration.subsec_nanos()))
}

fn not_found(id: &CellId) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-cells: cell {}/{} does not exist", id.class, id.id),
    )
}

fn unknown() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "rt-cells: unknown or malformed trash entry",
    )
}

fn already_exists(id: &CellId) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("rt-cells: cell {}/{} already exists", id.class, id.id),
    )
}
