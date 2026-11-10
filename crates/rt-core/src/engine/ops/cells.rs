use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use deno_core::op2;
use deno_core::{JsBuffer, OpState};

use rt_cells::{CellId, Engine, Next, OpenOptions, PurgeScope};

use super::super::RuntimeState;
use super::cells_reply::*;

pub(crate) use super::cells_state::CellsState;

#[op2]
#[serde]
pub(crate) async fn op_cell_open(
    state: Rc<RefCell<OpState>>,
    #[string] class: String,
    #[string] id: String,
    memory: bool,
    fenced: bool,
    #[string] engine: String,
    exclusive: bool,
) -> Result<OpenReply, io::Error> {
    let mut options = if memory {
        OpenOptions::memory()
    } else {
        OpenOptions::default()
    };
    options.fenced = fenced;
    options.exclusive = exclusive;
    options.engine = parse_engine(&engine)?;
    let cell_id = CellId::new(class, id);
    let cell = tokio::task::spawn_blocking(move || rt_cells::open(cell_id, options))
        .await
        .map_err(worker_failed)??;
    let seq = cell.seq();
    let cv = cell.cv();
    let epoch = cell.epoch();
    let mut state = state.borrow_mut();
    let rt = state.borrow_mut::<RuntimeState>();
    let handle = rt.cells.insert(cell);
    Ok(OpenReply {
        handle,
        seq,
        cv,
        epoch,
    })
}

#[op2]
#[serde]
pub(crate) fn op_cell_get(
    state: &mut OpState,
    handle: u32,
    #[buffer] key: &[u8],
) -> Result<Option<BytesReply>, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    Ok(cell.get(key)?.map(BytesReply))
}

#[op2(fast)]
pub(crate) fn op_cell_put(
    state: &mut OpState,
    handle: u32,
    #[buffer] key: &[u8],
    #[buffer] value: &[u8],
) -> Result<(), io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.put(key, value)
}

#[op2(fast)]
pub(crate) fn op_cell_delete(
    state: &mut OpState,
    handle: u32,
    #[buffer] key: &[u8],
) -> Result<(), io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.delete(key)
}

#[op2(fast)]
pub(crate) fn op_cell_put_if(
    state: &mut OpState,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
    #[buffer] key: &[u8],
    #[buffer] value: &[u8],
) -> Result<(), io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.put_if(&owner, epoch, key, value)
}

#[op2(fast)]
pub(crate) fn op_cell_delete_if(
    state: &mut OpState,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
    #[buffer] key: &[u8],
) -> Result<(), io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.delete_if(&owner, epoch, key)
}

#[op2]
#[serde]
pub(crate) fn op_cell_lease(
    state: &mut OpState,
    handle: u32,
    #[string] owner: String,
    ttl: u32,
) -> Result<LeaseReply, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    let lease = cell.lease(&owner, Duration::from_millis(u64::from(ttl)))?;
    Ok(LeaseReply::new(&cell, lease))
}

#[op2]
#[serde]
pub(crate) fn op_cell_renew(
    state: &mut OpState,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
    ttl: u32,
) -> Result<LeaseReply, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    let lease = cell.renew(&owner, epoch, Duration::from_millis(u64::from(ttl)))?;
    Ok(LeaseReply::new(&cell, lease))
}

#[op2]
#[serde]
pub(crate) fn op_cell_release(
    state: &mut OpState,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
) -> Result<CountersReply, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.release(&owner, epoch)?;
    Ok(CountersReply::new(&cell))
}

#[op2]
#[serde]
pub(crate) fn op_cell_owner(
    state: &mut OpState,
    handle: u32,
) -> Result<Option<LeaseReply>, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    Ok(cell.owner()?.map(|lease| LeaseReply::new(&cell, lease)))
}

#[op2]
#[serde]
pub(crate) fn op_cell_scan(
    state: &mut OpState,
    handle: u32,
    #[buffer] prefix: &[u8],
) -> Result<Vec<(BytesReply, BytesReply)>, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    Ok(pairs(cell.scan(prefix)?))
}

#[op2]
#[serde]
pub(crate) fn op_cell_scan_page(
    state: &mut OpState,
    handle: u32,
    #[buffer] prefix: &[u8],
    #[buffer] after: Option<&[u8]>,
    limit: u32,
) -> Result<ScanPageReply, io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    let (rows, next) = cell.scan_page(prefix, after, limit as usize)?;
    Ok(ScanPageReply {
        rows: pairs(rows),
        next: next.map(BytesReply),
    })
}

#[op2]
#[serde]
pub(crate) async fn op_cell_stat(
    #[string] class: String,
    #[string] id: String,
) -> Result<Option<CellStatReply>, io::Error> {
    let cell_id = CellId::new(class, id);
    let options = OpenOptions::default();
    let stat = tokio::task::spawn_blocking(move || rt_cells::stat(&cell_id, &options))
        .await
        .map_err(worker_failed)??;
    Ok(stat.map(CellStatReply::from))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_destroy(
    #[string] class: String,
    #[string] id: String,
) -> Result<TrashReply, io::Error> {
    let cell_id = CellId::new(class, id);
    let trashed =
        tokio::task::spawn_blocking(move || rt_cells::destroy(&cell_id, &OpenOptions::default()))
            .await
            .map_err(worker_failed)??;
    Ok(TrashReply::from(trashed))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_restore(#[string] token: String) -> Result<RestoreReply, io::Error> {
    let restored =
        tokio::task::spawn_blocking(move || rt_cells::restore(&token, &OpenOptions::default()))
            .await
            .map_err(worker_failed)??;
    Ok(RestoreReply::from(restored))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_trash() -> Result<Vec<TrashEntryReply>, io::Error> {
    let entries = tokio::task::spawn_blocking(|| rt_cells::trash(&OpenOptions::default()))
        .await
        .map_err(worker_failed)??;
    Ok(entries.into_iter().map(TrashEntryReply::from).collect())
}

#[op2]
#[serde]
pub(crate) async fn op_cell_list() -> Result<Vec<CellEntryReply>, io::Error> {
    let entries = tokio::task::spawn_blocking(|| rt_cells::list(&OpenOptions::default()))
        .await
        .map_err(worker_failed)??;
    Ok(entries.into_iter().map(CellEntryReply::from).collect())
}

#[op2]
#[serde]
pub(crate) async fn op_cell_purge(
    #[string] token: String,
    before: f64,
) -> Result<PurgeReply, io::Error> {
    let scope = if !token.is_empty() {
        PurgeScope::Token(token)
    } else if before.is_finite() && before > 0.0 {
        PurgeScope::Before(before.round() as u64)
    } else {
        PurgeScope::All
    };
    let purged =
        tokio::task::spawn_blocking(move || rt_cells::purge(&OpenOptions::default(), scope))
            .await
            .map_err(worker_failed)??;
    Ok(PurgeReply::from(purged))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_history(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[bigint] from: u64,
    limit: u32,
) -> Result<HistoryReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.history(from, limit as usize))
        .await
        .map_err(worker_failed)?
        .map(HistoryReply::from)
}

#[op2]
#[serde]
pub(crate) async fn op_cell_commit(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
) -> Result<CommitReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    let commit = tokio::task::spawn_blocking(move || cell.commit_with(&owner, epoch))
        .await
        .map_err(worker_failed)??;
    Ok(CommitReply::from(commit))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_export(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[bigint] from_seq: u64,
) -> Result<ExportReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || {
        let segment = cell.export(from_seq)?;
        let bytes = segment.encode()?;
        Ok(ExportReply {
            from_seq: segment.from_seq(),
            seq: segment.seq(),
            cv: segment.cv(),
            count: segment.len() as u64,
            snapshot_required: segment.snapshot_required(),
            bytes: BytesReply(bytes),
        })
    })
    .await
    .map_err(worker_failed)?
}

#[op2]
#[serde]
pub(crate) async fn op_cell_export_snapshot(
    state: Rc<RefCell<OpState>>,
    handle: u32,
) -> Result<ExportSnapshotReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || {
        let snapshot = cell.export_snapshot()?;
        Ok(ExportSnapshotReply {
            seq: snapshot.seq,
            cv: snapshot.cv,
            epoch: snapshot.epoch,
            bytes: BytesReply(snapshot.bytes),
        })
    })
    .await
    .map_err(worker_failed)?
}

#[op2]
#[serde]
pub(crate) async fn op_cell_apply_snapshot(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[buffer] snapshot: JsBuffer,
) -> Result<ApplyReply, io::Error> {
    let bytes = snapshot.to_vec();
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.apply_snapshot(&bytes))
        .await
        .map_err(worker_failed)?
        .map(ApplyReply::from)
}

#[op2]
#[serde]
pub(crate) async fn op_cell_replace_snapshot(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[buffer] snapshot: JsBuffer,
    #[bigint] expect_seq: u64,
) -> Result<ApplyReply, io::Error> {
    let bytes = snapshot.to_vec();
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.replace_snapshot(&bytes, expect_seq))
        .await
        .map_err(worker_failed)?
        .map(ApplyReply::from)
}

#[op2]
#[serde]
pub(crate) async fn op_cell_apply(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[buffer] segment: JsBuffer,
) -> Result<ApplyReply, io::Error> {
    let bytes = segment.to_vec();
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.apply_segment(&bytes))
        .await
        .map_err(worker_failed)?
        .map(ApplyReply::from)
}

#[op2]
#[serde]
pub(crate) async fn op_cell_apply_path(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[string] path: String,
) -> Result<ApplyReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.apply_file(std::path::Path::new(&path)))
        .await
        .map_err(worker_failed)?
        .map(ApplyReply::from)
}

#[op2(fast)]
pub(crate) fn op_cell_watch(
    state: &mut OpState,
    handle: u32,
    #[buffer] prefix: &[u8],
) -> Result<u32, io::Error> {
    let watch = state
        .borrow::<RuntimeState>()
        .cells
        .get(handle)?
        .watch(prefix)?;
    Ok(state
        .borrow_mut::<RuntimeState>()
        .cells
        .insert_watch(watch, handle))
}

#[op2]
#[serde]
pub(crate) fn op_cell_drain(
    state: &mut OpState,
    watch: u32,
) -> Result<Vec<CommitReply>, io::Error> {
    let commits = state.borrow::<RuntimeState>().cells.drain(watch)?;
    Ok(commits.into_iter().map(CommitReply::from).collect())
}

#[op2]
#[serde]
pub(crate) async fn op_cell_next(
    state: Rc<RefCell<OpState>>,
    watch: u32,
    #[bigint] cursor: u64,
) -> Result<NextReply, io::Error> {
    let watch = { state.borrow().borrow::<RuntimeState>().cells.watch(watch)? };
    match watch.next(cursor).await? {
        Next::Commit(commit) => Ok(NextReply::from(commit)),
        Next::Gap { from, to, cv } => Ok(NextReply {
            cursor: to,
            cv,
            delta: None,
            gap: Some(GapReply { from, to }),
        }),
    }
}

#[op2(fast)]
pub(crate) fn op_cell_unwatch(state: &mut OpState, watch: u32) {
    state.borrow_mut::<RuntimeState>().cells.unwatch(watch);
}

#[op2]
pub(crate) async fn op_cell_snapshot(
    state: Rc<RefCell<OpState>>,
    handle: u32,
) -> Result<(), io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    tokio::task::spawn_blocking(move || cell.snapshot())
        .await
        .map_err(worker_failed)?
}

#[op2(fast)]
pub(crate) fn op_cell_evict(state: &mut OpState, handle: u32) -> Result<(), io::Error> {
    let cell = state.borrow::<RuntimeState>().cells.get(handle)?;
    cell.evict()?;
    state.borrow_mut::<RuntimeState>().cells.close(handle);
    Ok(())
}

#[op2(fast)]
pub(crate) fn op_cell_close(state: &mut OpState, handle: u32) {
    state.borrow_mut::<RuntimeState>().cells.close(handle);
}

#[op2(fast)]
pub(crate) fn op_cell_quarantine(
    state: &mut OpState,
    handle: u32,
    #[bigint] peer_seq: u64,
) -> Result<(), io::Error> {
    state
        .borrow::<RuntimeState>()
        .cells
        .get(handle)?
        .quarantine(peer_seq)
}

#[op2]
#[serde]
pub(crate) fn op_cell_quarantined(
    state: &mut OpState,
    handle: u32,
) -> Result<Option<u64>, io::Error> {
    Ok(state
        .borrow::<RuntimeState>()
        .cells
        .get(handle)?
        .quarantined())
}

fn parse_engine(engine: &str) -> io::Result<Engine> {
    match engine {
        "" | "kv" => Ok(Engine::Kv),
        "sql" => Ok(Engine::Sql),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-cells: unknown engine {other:?}"),
        )),
    }
}

pub(super) fn worker_failed(error: tokio::task::JoinError) -> io::Error {
    io::Error::other(format!("rt-cells: blocking worker failed: {error}"))
}
