//! The GPUI-owned UI thread: it builds the dispatcher, opens windows, and
//! applies the command stream once per 16 ms tick.
//!
//! `Application` must be constructed on the thread that runs it, so this whole
//! module executes inside the `gpui-ui` thread started by [`crate::app`].

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    div, px, size, App, Application, AsyncApp, Context, Entity, IntoElement, Render, SharedString,
    Timer, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions as GpuiWindowOptions,
};

use crate::app::{push_event, Command, Event};
use crate::render::render_scene;
use crate::scene::{parse_color, Scene, WindowOptions};

const TICK: Duration = Duration::from_millis(16);

pub(crate) fn run_ui(
    receiver: Receiver<Command>,
    ready: Sender<Result<(), String>>,
    alive: Arc<AtomicBool>,
    start_error: &'static str,
) {
    let started = ready.clone();
    let running = alive.clone();
    let launched = Arc::new(AtomicBool::new(false));
    let launch_flag = launched.clone();
    let result = catch_unwind(AssertUnwindSafe(move || {
        let app = Application::new();
        app.run(move |cx| {
            spawn_loop(cx, receiver);
            launch_flag.store(true, Ordering::Relaxed);
            running.store(true, Ordering::Relaxed);
            let _ = started.send(Ok(()));
        });
    }));
    alive.store(false, Ordering::Relaxed);
    if result.is_err() || !launched.load(Ordering::Relaxed) {
        let _ = ready.send(Err(start_error.to_owned()));
    }
}

struct Root {
    id: u32,
    scene: Scene,
    background: gpui::Rgba,
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(self.background)
            .child(render_scene(&self.scene, self.id))
    }
}

struct OpenWindow {
    entity: Entity<Root>,
    handle: WindowHandle<Root>,
}

fn spawn_loop(cx: &mut App, receiver: Receiver<Command>) {
    cx.spawn(async move |cx| {
        let mut windows: HashMap<u32, OpenWindow> = HashMap::new();
        loop {
            Timer::after(TICK).await;
            let closed = cx.update(|cx| reconcile(cx, &mut windows)).unwrap_or(false);
            if closed || run_tick(cx, &mut windows, &receiver) {
                let _ = cx.update(|cx| cx.quit());
                break;
            }
        }
    })
    .detach();
}

fn run_tick(
    cx: &mut AsyncApp,
    windows: &mut HashMap<u32, OpenWindow>,
    receiver: &Receiver<Command>,
) -> bool {
    let commands = drain(receiver);
    cx.update(|cx| apply_commands(cx, windows, commands))
        .unwrap_or(false)
}

fn drain(receiver: &Receiver<Command>) -> Vec<Command> {
    let mut commands = Vec::new();
    while let Ok(command) = receiver.try_recv() {
        commands.push(command);
    }
    commands
}

fn apply_commands(
    cx: &mut App,
    windows: &mut HashMap<u32, OpenWindow>,
    commands: Vec<Command>,
) -> bool {
    commands.into_iter().fold(false, |quit, command| {
        apply_command(cx, windows, command) || quit
    })
}

fn apply_command(cx: &mut App, windows: &mut HashMap<u32, OpenWindow>, command: Command) -> bool {
    match command {
        Command::Open { id, options } => {
            open_window(cx, windows, id, options);
            false
        }
        Command::Render { id, scene } => {
            render_window(cx, windows, id, scene);
            false
        }
        Command::Title { id, title } => {
            set_title(cx, windows, id, title);
            false
        }
        Command::Close { id } => close_window(cx, windows, id),
        Command::Quit => true,
    }
}

fn open_window(
    cx: &mut App,
    windows: &mut HashMap<u32, OpenWindow>,
    id: u32,
    options: WindowOptions,
) {
    let background = parse_color(&options.background);
    let entity = cx.new(|_| Root {
        id,
        scene: Scene::default(),
        background,
    });
    let window_options = build_window_options(&options, cx);
    let handle = cx.open_window(window_options, |_, _| entity.clone());
    if let Ok(handle) = handle {
        windows.insert(id, OpenWindow { entity, handle });
    }
}

fn build_window_options(options: &WindowOptions, cx: &App) -> GpuiWindowOptions {
    GpuiWindowOptions {
        window_bounds: Some(WindowBounds::centered(
            size(px(options.width), px(options.height)),
            cx,
        )),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(options.title.clone())),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn render_window(cx: &mut App, windows: &HashMap<u32, OpenWindow>, id: u32, scene: Scene) {
    if let Some(window) = windows.get(&id) {
        let _ = window.entity.update(cx, |root, cx| {
            root.scene = scene;
            cx.notify();
        });
    }
}

fn set_title(cx: &mut App, windows: &HashMap<u32, OpenWindow>, id: u32, title: String) {
    if let Some(window) = windows.get(&id) {
        let _ = window
            .handle
            .update(cx, move |_, window, _| window.set_window_title(&title));
    }
}

fn close_window(cx: &mut App, windows: &mut HashMap<u32, OpenWindow>, id: u32) -> bool {
    let Some(window) = windows.remove(&id) else {
        return false;
    };
    let _ = window
        .handle
        .update(cx, |_, window, _| window.remove_window());
    push_event(id, Event::Closed);
    windows.is_empty()
}

fn reconcile(cx: &mut App, windows: &mut HashMap<u32, OpenWindow>) -> bool {
    let live: Vec<_> = cx
        .windows()
        .iter()
        .map(|handle| handle.window_id())
        .collect();
    let gone: Vec<u32> = windows
        .iter()
        .filter(|(_, window)| !live.contains(&window.handle.window_id()))
        .map(|(id, _)| *id)
        .collect();
    if gone.is_empty() {
        return false;
    }
    for id in gone {
        windows.remove(&id);
        push_event(id, Event::Closed);
    }
    windows.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe;

    impl Render for Probe {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().child("hello")
        }
    }

    #[test]
    fn a_window_opens_and_quits_on_a_spawned_thread() {
        // A headless CI box has no platform to open a window on.
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            Application::new().run(|cx| {
                cx.open_window(GpuiWindowOptions::default(), |_, cx| cx.new(|_| Probe))
                    .ok();
                cx.spawn(async move |cx| {
                    Timer::after(Duration::from_millis(500)).await;
                    let _ = cx.update(|cx| cx.quit());
                })
                .detach();
            });
            let _ = done.send(());
        });
        wait.recv_timeout(Duration::from_secs(15))
            .expect("the gpui app did not finish");
    }
}
