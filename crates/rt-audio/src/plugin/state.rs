use std::cell::RefCell;
use std::collections::HashMap;
use std::io;

use crate::{AudioContext, NodeId, ParamId};

thread_local! {
    static AUDIO: RefCell<AudioState> = RefCell::new(AudioState::new());
}

#[derive(Clone, Copy)]
pub(crate) struct NodeRef {
    pub(crate) context: u32,
    pub(crate) node: NodeId,
}

#[derive(Clone, Copy)]
pub(crate) struct ParamRef {
    pub(crate) context: u32,
    pub(crate) param: ParamId,
}

pub(crate) struct AudioState {
    pub(crate) contexts: HashMap<u32, AudioContext>,
    pub(crate) nodes: HashMap<u32, NodeRef>,
    pub(crate) params: HashMap<u32, ParamRef>,
    next_id: u32,
}

impl AudioState {
    fn new() -> Self {
        Self {
            contexts: HashMap::new(),
            nodes: HashMap::new(),
            params: HashMap::new(),
            next_id: 1,
        }
    }

    pub(crate) fn alloc(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }
}

pub(crate) fn with_audio<T>(body: impl FnOnce(&mut AudioState) -> T) -> T {
    AUDIO.with(|cell| body(&mut cell.borrow_mut()))
}

pub(crate) fn insert_context(state: &mut AudioState, context: AudioContext) -> u32 {
    let id = state.alloc();
    state.contexts.insert(id, context);
    id
}

pub(crate) fn register_node(state: &mut AudioState, context: u32, node: NodeId) -> u32 {
    let id = state.alloc();
    state.nodes.insert(id, NodeRef { context, node });
    id
}

pub(crate) fn resolve_node(state: &AudioState, node: u32) -> Result<NodeRef, io::Error> {
    state
        .nodes
        .get(&node)
        .copied()
        .ok_or_else(|| unknown("audio node", node))
}

pub(crate) fn resolve_param(state: &AudioState, param: u32) -> Result<ParamRef, io::Error> {
    state
        .params
        .get(&param)
        .copied()
        .ok_or_else(|| unknown("audio param", param))
}

pub(crate) fn with_context(
    state: &AudioState,
    context: u32,
    apply: impl FnOnce(&AudioContext) -> bool,
) -> Result<(), io::Error> {
    let context_ref = state
        .contexts
        .get(&context)
        .ok_or_else(|| unknown("audio context", context))?;
    if apply(context_ref) {
        Ok(())
    } else {
        Err(invalid("the audio node is not valid for this operation"))
    }
}

pub(crate) fn unknown(what: &str, id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:audio: unknown {what} {id}"),
    )
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("rt:audio: {message}"))
}
