use std::io;
use std::path::PathBuf;

pub const DEFAULT_ROTATE_RECORDS: u64 = 4096;
pub const DEFAULT_ROTATE_BYTES: u64 = 16 << 20;
pub const DEFAULT_HISTORY_LIMIT: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Kv,
    Sql,
}

#[derive(Clone, Debug)]
pub struct OpenOptions {
    pub memory: bool,
    pub root: Option<PathBuf>,
    pub fenced: bool,
    pub exclusive: bool,
    pub rotate_after_records: u64,
    pub rotate_after_bytes: u64,
    pub history_limit: usize,
    pub engine: Engine,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            memory: false,
            root: None,
            fenced: false,
            exclusive: false,
            rotate_after_records: DEFAULT_ROTATE_RECORDS,
            rotate_after_bytes: DEFAULT_ROTATE_BYTES,
            history_limit: DEFAULT_HISTORY_LIMIT,
            engine: Engine::default(),
        }
    }
}

impl OpenOptions {
    pub fn memory() -> Self {
        Self {
            memory: true,
            ..Self::default()
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            ..Self::default()
        }
    }

    pub(crate) fn state_root(&self) -> io::Result<PathBuf> {
        if let Some(root) = &self.root {
            return Ok(root.clone());
        }
        Ok(rt_paths::state_dir())
    }
}
