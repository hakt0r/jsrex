use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use crate::frame::Frame;
use crate::input::InputState;
use crate::mesh::Mesh;

#[derive(Debug)]
pub enum MeshCmd {
    Create { id: u32, mesh: Mesh },
    Destroy { id: u32 },
}

#[derive(Default)]
pub struct SharedState {
    pub input: InputState,
    pub adapter: String,
    pub backend: String,
}

pub struct Shared {
    pub frame: Mutex<Option<Frame>>,
    pub meshes: Mutex<Vec<MeshCmd>>,
    pub state: Mutex<SharedState>,
    next_mesh: AtomicU32,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            frame: Mutex::new(None),
            meshes: Mutex::new(Vec::new()),
            state: Mutex::new(SharedState::default()),
            next_mesh: AtomicU32::new(1),
        }
    }

    pub fn set_frame(&self, frame: Frame) {
        *lock(&self.frame) = Some(frame);
    }

    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.frame).take()
    }

    pub fn push_mesh(&self, cmd: MeshCmd) {
        lock(&self.meshes).push(cmd);
    }

    pub fn take_meshes(&self) -> Vec<MeshCmd> {
        std::mem::take(&mut *lock(&self.meshes))
    }

    pub fn next_mesh_id(&self) -> u32 {
        let id = self.next_mesh.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            self.next_mesh.store(2, Ordering::Relaxed);
            1
        } else {
            id
        }
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}
