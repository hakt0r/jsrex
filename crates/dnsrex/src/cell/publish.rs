use std::io;
use std::path::Path;
use std::time::Duration;

use super::{blob, open, KEY};

pub struct Publish {
    pub seq: u64,
    pub cv: u64,
    pub epoch: u64,
}

pub fn publish_cell(cell: &rt_cells::Cell, data: &str, owner: &str) -> io::Result<Publish> {
    crate::zone::parse(data).map_err(|error| {
        io::Error::new(io::ErrorKind::InvalidData, error.to_string())
    })?;
    publish_valid(cell, data, owner)
}

pub fn publish_valid(cell: &rt_cells::Cell, data: &str, owner: &str) -> io::Result<Publish> {
    let lease = cell.lease(owner, Duration::from_secs(30))?;
    let result = commit(cell, owner, lease.epoch, data);
    let _ = cell.release(owner, lease.epoch);
    result
}

pub fn publish(
    state: &Path,
    class: &str,
    id: &str,
    data: &str,
    owner: &str,
) -> io::Result<Publish> {
    let cell = open(state, class, id)?;
    publish_cell(&cell, data, owner)
}

fn commit(
    cell: &rt_cells::Cell,
    owner: &str,
    epoch: u64,
    data: &str,
) -> io::Result<Publish> {
    cell.put_if(owner, epoch, KEY, &blob(data))?;
    let commit = cell.commit()?;
    Ok(Publish {
        seq: commit.seq,
        cv: commit.cv,
        epoch: cell.epoch(),
    })
}
