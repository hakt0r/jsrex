use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use deno_core::op2;
use deno_core::OpState;

use super::super::RuntimeState;

/// `op_async_scope_new` — create a detached scope; returns its id.
#[op2(fast)]
pub(crate) fn op_async_scope_new(state: &mut OpState) -> u32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let id = rt.alloc_handle();
    rt.scopes.insert(id, rt_async::Scope::detached());
    id
}

/// `op_async_scope_dispose` — dispose a scope (LIFO disposer cascade).
#[op2(fast)]
pub(crate) fn op_async_scope_dispose(state: &mut OpState, id: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.scopes.remove(&id) {
        Some(scope) => {
            scope.dispose();
            true
        }
        None => false,
    }
}

/// `op_async_scope_track` — register a disposable inside a scope.
///
/// JS disposer functions cannot cross the bridge as Rust closures, so this
/// registers a no-op placeholder and reports whether the scope existed.
#[op2(fast)]
pub(crate) fn op_async_scope_track(state: &mut OpState, id: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.scopes.get(&id) {
        Some(scope) => {
            scope.track(|| {});
            true
        }
        None => false,
    }
}

/// `op_async_join` — await a set of tasks.
///
/// The tasks are JS promises; there is no Rust representation to join here.
#[op2(fast)]
pub(crate) fn op_async_join() -> Result<(), io::Error> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rt:async join runs on the JS surface (`rt:async` is pure JS)",
    ))
}

/// `op_async_waitgroup_new` — create a wait group; returns its id.
#[op2(fast)]
pub(crate) fn op_async_waitgroup_new(state: &mut OpState) -> u32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let id = rt.alloc_handle();
    rt.waitgroups.insert(id, rt_async::WaitGroup::new());
    id
}

/// `op_async_waitgroup_add` — raise the counter by `n`.
#[op2(fast)]
pub(crate) fn op_async_waitgroup_add(
    state: &mut OpState,
    id: u32,
    n: u32,
) -> Result<(), io::Error> {
    let rt = state.borrow::<RuntimeState>();
    let group = rt
        .waitgroups
        .get(&id)
        .ok_or_else(|| unknown_handle("wait group", id))?;
    group.add(n as usize);
    Ok(())
}

/// `op_async_waitgroup_done` — lower the counter by one.
#[op2(fast)]
pub(crate) fn op_async_waitgroup_done(state: &mut OpState, id: u32) -> Result<(), io::Error> {
    let rt = state.borrow::<RuntimeState>();
    let group = rt
        .waitgroups
        .get(&id)
        .ok_or_else(|| unknown_handle("wait group", id))?;
    group.done();
    Ok(())
}

/// `op_async_waitgroup_wait` — resolve when the counter reaches zero.
#[op2]
pub(crate) async fn op_async_waitgroup_wait(
    state: Rc<RefCell<OpState>>,
    id: u32,
) -> Result<(), io::Error> {
    let group = {
        let state = state.borrow();
        state
            .borrow::<RuntimeState>()
            .waitgroups
            .get(&id)
            .cloned()
            .ok_or_else(|| unknown_handle("wait group", id))?
    };
    group.wait().await;
    Ok(())
}

/// `op_async_semaphore_new` — create a weighted semaphore; returns its id.
#[op2(fast)]
pub(crate) fn op_async_semaphore_new(state: &mut OpState, permits: u32) -> u32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let id = rt.alloc_handle();
    rt.semaphores
        .insert(id, rt_async::Semaphore::new(permits as usize));
    id
}

/// `op_async_semaphore_acquire` — acquire `n` permits, awaiting FIFO order;
/// returns the id of the held permit.
#[op2]
pub(crate) async fn op_async_semaphore_acquire(
    state: Rc<RefCell<OpState>>,
    id: u32,
    n: u32,
) -> Result<u32, io::Error> {
    let semaphore = {
        let state = state.borrow();
        state
            .borrow::<RuntimeState>()
            .semaphores
            .get(&id)
            .cloned()
            .ok_or_else(|| unknown_handle("semaphore", id))?
    };
    let permit = semaphore.acquire(n as usize).await;
    let mut state = state.borrow_mut();
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let permit_id = rt.alloc_handle();
    rt.permits.insert(permit_id, permit);
    Ok(permit_id)
}

/// `op_async_semaphore_release` — release a held permit.
#[op2(fast)]
pub(crate) fn op_async_semaphore_release(state: &mut OpState, permit: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.permits.remove(&permit).is_some()
}

pub(crate) fn unknown_handle(what: &str, id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:async: unknown {what} {id}"),
    )
}
