use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};

use winit::event_loop::EventLoopProxy;

use crate::error::gfx;
use crate::frame::parse_frame;
use crate::host::{self, UserEvent};
use crate::mesh::parse_mesh;
use crate::options::parse_window_options;
use crate::shared::{lock, MeshCmd, Shared};

const STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const CLOSE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(2000);

struct WindowSlot {
    shared: Arc<Shared>,
    proxy: EventLoopProxy<UserEvent>,
}

#[derive(Default)]
struct HostState {
    proxy: Option<EventLoopProxy<UserEvent>>,
    error: Option<String>,
}

static HOST: Mutex<HostState> = Mutex::new(HostState {
    proxy: None,
    error: None,
});

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn windows() -> &'static Mutex<HashMap<u32, WindowSlot>> {
    static WINDOWS: OnceLock<Mutex<HashMap<u32, WindowSlot>>> = OnceLock::new();
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn display_available() -> bool {
    let display = std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty());
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
    display || wayland
}

pub fn open(json: &str) -> Result<u32, String> {
    display_required()?;
    let options = parse_window_options(json)?;
    let proxy = ensure_host()?;
    let shared = Arc::new(Shared::new());
    let id = insert_slot(&proxy, shared.clone())?;
    let (ready_tx, ready_rx) = mpsc::channel();
    let sent = proxy.send_event(UserEvent::Open {
        id,
        options,
        shared,
        ready: ready_tx,
    });
    if sent.is_err() {
        lock(windows()).remove(&id);
        return Err(gfx("window host is gone"));
    }
    match ready_rx.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(())) => Ok(id),
        Ok(Err(error)) => {
            lock(windows()).remove(&id);
            Err(error)
        }
        Err(_) => {
            lock(windows()).remove(&id);
            let (done_tx, _done_rx) = mpsc::channel();
            let _ = proxy.send_event(UserEvent::Close { id, done: done_tx });
            Err(gfx("window did not start in time"))
        }
    }
}

pub fn close(id: u32) -> Result<(), String> {
    let slot = lock(windows())
        .remove(&id)
        .ok_or_else(|| gfx(format!("unknown window {id}")))?;
    let (done_tx, done_rx) = mpsc::channel();
    if slot
        .proxy
        .send_event(UserEvent::Close { id, done: done_tx })
        .is_ok()
    {
        let _ = done_rx.recv_timeout(CLOSE_TIMEOUT);
    }
    Ok(())
}

pub fn quit() -> Result<(), String> {
    let slots: Vec<(u32, WindowSlot)> = lock(windows()).drain().collect();
    let mut waits = Vec::new();
    for (id, slot) in slots {
        let (done_tx, done_rx) = mpsc::channel();
        if slot
            .proxy
            .send_event(UserEvent::Close { id, done: done_tx })
            .is_ok()
        {
            waits.push(done_rx);
        }
    }
    for rx in waits {
        let _ = rx.recv_timeout(CLOSE_TIMEOUT);
    }
    Ok(())
}

pub fn set_fullscreen(id: u32, enabled: bool) -> Result<(), String> {
    let slot = slot(id)?;
    slot.proxy
        .send_event(UserEvent::Fullscreen { id, enabled })
        .map_err(|_| gfx("window host is gone"))
}

pub fn mesh_create(id: u32, bytes: &[u8]) -> Result<u32, String> {
    let mesh = parse_mesh(bytes)?;
    let slot = slot(id)?;
    let mesh_id = slot.shared.next_mesh_id();
    slot.shared.push_mesh(MeshCmd::Create { id: mesh_id, mesh });
    wake(&slot.proxy, id)?;
    Ok(mesh_id)
}

pub fn mesh_destroy(id: u32, mesh_id: u32) -> Result<(), String> {
    let slot = slot(id)?;
    slot.shared.push_mesh(MeshCmd::Destroy { id: mesh_id });
    wake(&slot.proxy, id)
}

pub fn submit(id: u32, bytes: &[u8]) -> Result<(), String> {
    let frame = parse_frame(bytes)?;
    let slot = slot(id)?;
    slot.shared.set_frame(frame);
    wake(&slot.proxy, id)
}

pub fn input_json(id: u32) -> Result<String, String> {
    let slot = slot(id)?;
    let mut guard = lock(&slot.shared.state);
    guard.input.poll_json()
}

pub fn info_json(id: u32) -> Result<String, String> {
    let slot = slot(id)?;
    let guard = lock(&slot.shared.state);
    let value = serde_json::json!({
        "adapter": guard.adapter,
        "backend": guard.backend,
        "width": guard.input.width,
        "height": guard.input.height,
    });
    serde_json::to_string(&value).map_err(|error| gfx(format!("info: {error}")))
}

fn display_required() -> Result<(), String> {
    if display_available() {
        return Ok(());
    }
    Err(gfx("no DISPLAY or WAYLAND_DISPLAY to open a native window"))
}

fn ensure_host() -> Result<EventLoopProxy<UserEvent>, String> {
    let mut host = lock(&HOST);
    if let Some(error) = &host.error {
        return Err(error.clone());
    }
    if let Some(proxy) = &host.proxy {
        return Ok(proxy.clone());
    }
    let (tx, rx) = mpsc::channel();
    host::spawn(tx);
    match rx.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(proxy)) => {
            host.proxy = Some(proxy.clone());
            Ok(proxy)
        }
        Ok(Err(error)) => {
            host.error = Some(error.clone());
            Err(error)
        }
        Err(_) => {
            let error = gfx("window host did not start in time");
            host.error = Some(error.clone());
            Err(error)
        }
    }
}

fn insert_slot(
    proxy: &EventLoopProxy<UserEvent>,
    shared: Arc<Shared>,
) -> Result<u32, String> {
    let mut map = lock(windows());
    let id = allocate_id(&map);
    map.insert(
        id,
        WindowSlot {
            shared,
            proxy: proxy.clone(),
        },
    );
    Ok(id)
}

fn allocate_id(map: &HashMap<u32, WindowSlot>) -> u32 {
    loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let id = if id == 0 { 1 } else { id };
        if !map.contains_key(&id) {
            return id;
        }
    }
}

fn slot(id: u32) -> Result<WindowSlot, String> {
    let map = lock(windows());
    map.get(&id)
        .map(|slot| WindowSlot {
            shared: slot.shared.clone(),
            proxy: slot.proxy.clone(),
        })
        .ok_or_else(|| gfx(format!("unknown window {id}")))
}

fn wake(proxy: &EventLoopProxy<UserEvent>, id: u32) -> Result<(), String> {
    proxy
        .send_event(UserEvent::Wake { id })
        .map_err(|_| gfx("window host is gone"))
}
