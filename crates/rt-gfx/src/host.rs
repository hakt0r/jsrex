use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::PhysicalKey;
use winit::window::{Fullscreen, Window, WindowId};

use crate::error::gfx;
use crate::frame::Frame;
use crate::gamepad::Pads;
use crate::input;
use crate::options::WindowOptions;
use crate::render::Renderer;
use crate::shared::{lock, Shared};

pub enum UserEvent {
    Open {
        id: u32,
        options: WindowOptions,
        shared: Arc<Shared>,
        ready: Sender<Result<(), String>>,
    },
    Close {
        id: u32,
        done: Sender<()>,
    },
    Fullscreen {
        id: u32,
        enabled: bool,
    },
    Wake {
        id: u32,
    },
}

pub fn spawn(ready: Sender<Result<EventLoopProxy<UserEvent>, String>>) {
    let fallback = ready.clone();
    let sent = Arc::new(AtomicBool::new(false));
    let thread_sent = sent.clone();
    let spawned = std::thread::Builder::new()
        .name("rt-gfx-window".to_owned())
        .spawn(move || run(ready, thread_sent));
    if let Err(error) = spawned {
        if !sent.load(Ordering::Relaxed) {
            let _ = fallback.send(Err(gfx(format!(
                "could not spawn window thread: {error}"
            ))));
        }
    }
}

fn run(ready: Sender<Result<EventLoopProxy<UserEvent>, String>>, sent: Arc<AtomicBool>) {
    let fallback = ready.clone();
    let outcome_sent = sent.clone();
    let outcome = catch_unwind(AssertUnwindSafe(move || {
        let Some(event_loop) = build_loop(&ready, &sent) else {
            return;
        };
        let proxy = event_loop.create_proxy();
        sent.store(true, Ordering::Relaxed);
        if ready.send(Ok(proxy)).is_err() {
            return;
        }
        let mut host = Host::new();
        if let Err(error) = event_loop.run_app(&mut host) {
            eprintln!("{}", gfx(format!("window host stopped: {error}")));
        }
    }));
    if outcome.is_err() && !outcome_sent.load(Ordering::Relaxed) {
        let _ = fallback.send(Err(gfx("window thread panicked")));
    }
}

fn build_loop(
    ready: &Sender<Result<EventLoopProxy<UserEvent>, String>>,
    sent: &AtomicBool,
) -> Option<EventLoop<UserEvent>> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::wayland::EventLoopBuilderExtWayland;
        builder.with_any_thread(true);
    }
    match builder.build() {
        Ok(event_loop) => Some(event_loop),
        Err(error) => {
            sent.store(true, Ordering::Relaxed);
            let _ = ready.send(Err(gfx(format!("event loop: {error}"))));
            None
        }
    }
}

struct Host {
    windows: HashMap<u32, WindowState>,
    winit_ids: HashMap<WindowId, u32>,
    pads: Pads,
}

impl Host {
    fn new() -> Self {
        Self {
            windows: HashMap::new(),
            winit_ids: HashMap::new(),
            pads: Pads::new(),
        }
    }

    fn open(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: u32,
        options: WindowOptions,
        shared: Arc<Shared>,
        ready: Sender<Result<(), String>>,
    ) {
        match WindowState::create(event_loop, options, shared) {
            Ok(state) => {
                let winit_id = state.window.id();
                state.window.request_redraw();
                self.winit_ids.insert(winit_id, id);
                self.windows.insert(id, state);
                let _ = ready.send(Ok(()));
            }
            Err(error) => {
                let _ = ready.send(Err(error));
            }
        }
    }

    fn close(&mut self, id: u32) {
        if let Some(state) = self.windows.remove(&id) {
            self.winit_ids.remove(&state.window.id());
            drop(state);
        }
    }
}

impl ApplicationHandler<UserEvent> for Host {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Open {
                id,
                options,
                shared,
                ready,
            } => self.open(event_loop, id, options, shared, ready),
            UserEvent::Close { id, done } => {
                self.close(id);
                let _ = done.send(());
            }
            UserEvent::Fullscreen { id, enabled } => {
                if let Some(state) = self.windows.get(&id) {
                    state.set_fullscreen(enabled);
                }
            }
            UserEvent::Wake { id } => {
                if let Some(state) = self.windows.get(&id) {
                    state.window.request_redraw();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(&id) = self.winit_ids.get(&window_id) else {
            return;
        };
        if let Some(state) = self.windows.get_mut(&id) {
            state.handle_event(event);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        let pads = &mut self.pads;
        for state in self.windows.values_mut() {
            {
                let mut guard = lock(&state.shared.state);
                pads.poll(&mut guard.input);
            }
            if !state.closed && state.renderer.is_some() {
                state.window.request_redraw();
            }
        }
    }
}

struct WindowState {
    window: Arc<Window>,
    shared: Arc<Shared>,
    renderer: Option<Renderer>,
    last_frame: Frame,
    last_tick: Instant,
    fps: f32,
    closed: bool,
}

impl WindowState {
    fn create(
        event_loop: &ActiveEventLoop,
        options: WindowOptions,
        shared: Arc<Shared>,
    ) -> Result<Self, String> {
        let window = Arc::new(create_window(event_loop, &options)?);
        let renderer = Renderer::new(window.clone(), &options)?;
        let (adapter, backend) = renderer.info();
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        {
            let mut guard = lock(&shared.state);
            guard.input.set_size(width, height);
            guard.adapter = adapter;
            guard.backend = backend;
        }
        Ok(Self {
            window,
            shared,
            renderer: Some(renderer),
            last_frame: Frame::default(),
            last_tick: Instant::now(),
            fps: 0.0,
            closed: false,
        })
    }

    fn handle_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.mark_closed(),
            WindowEvent::Resized(size) => self.handle_resized(size),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(&event),
            WindowEvent::CursorMoved { position, .. } => {
                lock(&self.shared.state)
                    .input
                    .mouse_moved(position.x, position.y);
            }
            WindowEvent::MouseInput { state, button, .. } => self.handle_mouse(state, button),
            _ => {}
        }
    }

    fn mark_closed(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        lock(&self.shared.state).input.set_closed();
        self.renderer = None;
        self.window.set_visible(false);
    }

    fn handle_resized(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        lock(&self.shared.state)
            .input
            .set_size(size.width, size.height);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.resize(size.width, size.height);
        }
    }

    fn redraw(&mut self) {
        if self.closed {
            return;
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        if let Some(frame) = self.shared.take_frame() {
            self.last_frame = frame;
        }
        for cmd in self.shared.take_meshes() {
            renderer.apply_mesh(cmd);
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;
        if dt > 0.0001 {
            update_fps(&mut self.fps, 1.0 / dt);
        }
        renderer.render(&self.last_frame);
        let size = self.window.inner_size();
        {
            let mut guard = lock(&self.shared.state);
            guard.input.set_fps(self.fps);
            guard.input.set_size(size.width, size.height);
        }
        self.window.request_redraw();
    }

    fn handle_key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        let name = input::key_name(code);
        let mut guard = lock(&self.shared.state);
        match event.state {
            ElementState::Pressed => guard.input.key_down(name, event.repeat),
            ElementState::Released => guard.input.key_up(&name),
        }
    }

    fn handle_mouse(&mut self, element: ElementState, button: MouseButton) {
        let Some(name) = input::mouse_button_name(button) else {
            return;
        };
        lock(&self.shared.state)
            .input
            .mouse_button(name, element == ElementState::Pressed);
    }

    fn set_fullscreen(&self, enabled: bool) {
        if enabled {
            self.window
                .set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else {
            self.window.set_fullscreen(None);
        }
    }
}

fn create_window(event_loop: &ActiveEventLoop, options: &WindowOptions) -> Result<Window, String> {
    let mut attributes = Window::default_attributes()
        .with_title(options.title.clone())
        .with_inner_size(LogicalSize::new(options.width as f64, options.height as f64))
        .with_resizable(options.resizable);
    if options.fullscreen {
        attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
    }
    event_loop
        .create_window(attributes)
        .map_err(|error| gfx(format!("create window: {error}")))
}

fn update_fps(fps: &mut f32, sample: f32) {
    if !sample.is_finite() || sample <= 0.0 {
        return;
    }
    let sample = sample.min(1000.0);
    if *fps <= 0.0 {
        *fps = sample;
    } else {
        *fps += (sample - *fps) * (2.0 / 31.0);
    }
}
