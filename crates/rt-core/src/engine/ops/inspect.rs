//! Live-inspector sessions.
//!
//! `RuntimeOptions::attachable` creates the V8 inspector on the isolate at
//! startup but binds no transport. These ops open a session on that running
//! isolate, exchange CDP frames, and close it. The runtime never restarts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use deno_core::op2;
use deno_core::{
    InspectorMsg, InspectorSessionKind, JsRuntimeInspector, LocalInspectorSession, OpState,
};

/// The inspector created for an attachable runtime, kept where ops can reach it.
pub(crate) struct InspectorHandle(pub Rc<JsRuntimeInspector>);

struct Session {
    local: LocalInspectorSession,
    out: Rc<RefCell<Vec<String>>>,
}

#[derive(Default)]
struct Inspectors {
    next: u32,
    sessions: HashMap<u32, Session>,
}

fn inspectors(state: &mut OpState) -> &mut Inspectors {
    if !state.has::<Inspectors>() {
        state.put(Inspectors::default());
    }
    state.borrow_mut::<Inspectors>()
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "inspector is not enabled for this runtime",
    )
}

fn unknown_session() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "no such inspector session")
}

/// `op_core_inspect_open` — start a CDP session on the live isolate.
#[op2(fast)]
pub(crate) fn op_core_inspect_open(state: &mut OpState) -> Result<u32, io::Error> {
    let inspector = {
        let handle = state
            .try_borrow::<InspectorHandle>()
            .ok_or_else(unsupported)?;
        Rc::clone(&handle.0)
    };
    let out = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&out);
    let callback: deno_core::InspectorSessionSend = Box::new(move |message: InspectorMsg| {
        sink.borrow_mut().push(message.content);
    });
    let local = JsRuntimeInspector::create_local_session(
        inspector,
        callback,
        InspectorSessionKind::NonBlocking {
            wait_for_disconnect: false,
        },
    );
    let inspectors = inspectors(state);
    let id = inspectors.next;
    inspectors.next = inspectors.next.wrapping_add(1);
    inspectors.sessions.insert(id, Session { local, out });
    Ok(id)
}

/// `op_core_inspect_send` — dispatch one frontend message into the session.
#[op2(fast)]
pub(crate) fn op_core_inspect_send(
    state: &mut OpState,
    #[smi] id: u32,
    #[string] message: String,
) -> Result<(), io::Error> {
    let inspectors = state
        .try_borrow_mut::<Inspectors>()
        .ok_or_else(unknown_session)?;
    let session = inspectors
        .sessions
        .get_mut(&id)
        .ok_or_else(unknown_session)?;
    session.local.dispatch(message);
    Ok(())
}

/// `op_core_inspect_poll` — take the messages the session produced since the
/// last poll; `None` once the session is closed.
#[op2]
#[serde]
pub(crate) fn op_core_inspect_poll(
    state: &mut OpState,
    #[smi] id: u32,
) -> Result<Option<Vec<String>>, io::Error> {
    let Some(inspectors) = state.try_borrow::<Inspectors>() else {
        return Ok(None);
    };
    let Some(session) = inspectors.sessions.get(&id) else {
        return Ok(None);
    };
    let messages = std::mem::take(&mut *session.out.borrow_mut());
    Ok(Some(messages))
}

/// `op_core_inspect_close` — drop the session. The isolate keeps running.
#[op2(fast)]
pub(crate) fn op_core_inspect_close(state: &mut OpState, #[smi] id: u32) {
    if state.has::<Inspectors>() {
        state.borrow_mut::<Inspectors>().sessions.remove(&id);
    }
}
