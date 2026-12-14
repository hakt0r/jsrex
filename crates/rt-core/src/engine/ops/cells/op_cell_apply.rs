use super::*;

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


pub(crate) fn parse_engine(engine: &str) -> io::Result<Engine> {
    match engine {
        "" | "kv" => Ok(Engine::Kv),
        "sql" => Ok(Engine::Sql),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-cells: unknown engine {other:?}"),
        )),
    }
}


pub(crate) fn worker_failed(error: tokio::task::JoinError) -> io::Error {
    io::Error::other(format!("rt-cells: blocking worker failed: {error}"))
}
