//! The WebKitGTK webview host — **feature `webview`, off by default**.
//!
//! [`run`] must own the thread it is called on: it initialises GTK there and
//! blocks in the GTK main loop. The `rt:ui/webview` module starts a thread for
//! exactly that, so the runtime keeps its own thread. The host owns one GTK
//! window per id, pumps the command channel from the GTK loop, and pushes
//! [`UiEvent`]s back; it never calls into the runtime synchronously
//! (CONTRACTS §3).
//!
//! The feature is off by default because building it needs `libgtk-3` and
//! WebKitGTK ≥ 2.40 (plus `pkg-config`) installed. With the feature off, this
//! module is not compiled and the crate has no GTK system dependency.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use javascriptcore::ValueExt;
use webkit2gtk::{LoadEvent, UserContentManagerExt, WebViewExt};

use crate::channel::{UiCommand, UiCommands, UiEvent, UiEventSender, WindowOptions};

/// How often the GTK main loop polls the command channel, in milliseconds.
pub const COMMAND_POLL_MS: u32 = 4;

/// The page-side bridge name. `scene.js` posts clicks through it.
pub const MESSAGE_HANDLER: &str = "jsrex";

/// Failure to bring up the webview host.
#[derive(Debug)]
pub enum WebviewError {
    /// `gtk::init` failed (e.g. no display, or GTK already initialised).
    Gtk(glib::BoolError),
}

impl fmt::Display for WebviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebviewError::Gtk(err) => write!(f, "gtk init failed: {err}"),
        }
    }
}

impl std::error::Error for WebviewError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WebviewError::Gtk(err) => Some(err),
        }
    }
}

struct Hosted {
    window: gtk::Window,
    webview: webkit2gtk::WebView,
    open: bool,
}

/// Run the webview host on the calling thread until the last window closes.
///
/// `on_ready` reports whether GTK came up, so `open` can fail before posting a
/// command to a host that will never run. The runtime is never called into
/// synchronously from here.
pub fn run<F>(commands: UiCommands, events: UiEventSender, on_ready: F) -> Result<(), WebviewError>
where
    F: FnOnce(Result<(), String>),
{
    if let Err(error) = gtk::init() {
        on_ready(Err(format!("gtk init failed: {error}")));
        return Err(WebviewError::Gtk(error));
    }
    on_ready(Ok(()));

    let windows: Rc<RefCell<HashMap<u32, Hosted>>> = Rc::new(RefCell::new(HashMap::new()));
    {
        let windows = Rc::clone(&windows);
        let events = events.clone();
        glib::timeout_add_local(
            Duration::from_millis(u64::from(COMMAND_POLL_MS)),
            move || {
                for command in commands.drain() {
                    apply(command, &windows, &events);
                }
                glib::ControlFlow::Continue
            },
        );
    }

    gtk::main();
    let remaining: Vec<u32> = windows.borrow().keys().copied().collect();
    for id in remaining {
        events.send(UiEvent::Closed { id });
    }
    // WebKit views are destroyed off the process main thread here, which the
    // toolkit does not tolerate; the windows are hidden on close and their
    // widgets leaked until process exit instead.
    std::mem::forget(windows);
    Ok(())
}

fn apply(command: UiCommand, windows: &Rc<RefCell<HashMap<u32, Hosted>>>, events: &UiEventSender) {
    match command {
        UiCommand::Open { id, options } => open(id, options, windows, events),
        UiCommand::LoadHtml { id, html } => {
            if let Some(view) = webview_of(windows, id) {
                view.load_html(&html, None);
            }
        }
        UiCommand::Eval { id, source } => {
            if let Some(view) = webview_of(windows, id) {
                evaluate(&view, events, id, source);
            }
        }
        UiCommand::SetTitle { id, title } => {
            if let Some(window) = window_of(windows, id) {
                window.set_title(&title);
            }
        }
        UiCommand::Close { id } => close_window(id, windows, events),
        UiCommand::Quit => {
            let all: Vec<gtk::Window> = windows
                .borrow()
                .values()
                .map(|hosted| hosted.window.clone())
                .collect();
            for window in all {
                window.hide();
            }
            gtk::main_quit();
        }
    }
}

fn open(
    id: u32,
    options: WindowOptions,
    windows: &Rc<RefCell<HashMap<u32, Hosted>>>,
    events: &UiEventSender,
) {
    let manager = webkit2gtk::UserContentManager::new();
    manager.register_script_message_handler(MESSAGE_HANDLER);
    {
        let events = events.clone();
        manager.connect_script_message_received(Some(MESSAGE_HANDLER), move |_, result| {
            let Some(value) = result.js_value() else {
                return;
            };
            events.send(UiEvent::Message {
                id,
                data: value.to_str().to_string(),
            });
        });
    }

    let webview = webkit2gtk::WebView::with_user_content_manager(&manager);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(&options.title);
    window.set_default_size(options.width, options.height);
    window.add(&webview);

    {
        let windows = Rc::clone(windows);
        let events = events.clone();
        window.connect_delete_event(move |window, _| {
            window.hide();
            close_window(id, &windows, &events);
            glib::Propagation::Stop
        });
    }

    {
        let events = events.clone();
        webview.connect_load_changed(move |_, event| {
            if event == LoadEvent::Finished {
                events.send(UiEvent::Loaded { id });
            }
        });
    }

    window.show_all();
    if let Some(url) = options.url.clone() {
        webview.load_uri(&url);
    }
    windows.borrow_mut().insert(
        id,
        Hosted {
            window,
            webview,
            open: true,
        },
    );
    events.send(UiEvent::Ready { id });
}

fn close_window(id: u32, windows: &Rc<RefCell<HashMap<u32, Hosted>>>, events: &UiEventSender) {
    let window = {
        let mut map = windows.borrow_mut();
        match map.get_mut(&id) {
            Some(hosted) if hosted.open => {
                hosted.open = false;
                Some(hosted.window.clone())
            }
            _ => None,
        }
    };
    let Some(window) = window else {
        return;
    };
    window.hide();
    events.send(UiEvent::Closed { id });
    if windows.borrow().values().all(|hosted| !hosted.open) {
        gtk::main_quit();
    }
}

fn evaluate(view: &webkit2gtk::WebView, events: &UiEventSender, id: u32, source: String) {
    let events = events.clone();
    view.evaluate_javascript(
        &source,
        None,
        None,
        None::<&gtk::gio::Cancellable>,
        move |result| {
            if let Err(err) = result {
                events.send(UiEvent::Error {
                    id,
                    message: format!("evaluate_javascript: {err}"),
                });
            }
        },
    );
}

fn window_of(windows: &Rc<RefCell<HashMap<u32, Hosted>>>, id: u32) -> Option<gtk::Window> {
    windows
        .borrow()
        .get(&id)
        .map(|hosted| hosted.window.clone())
}

fn webview_of(windows: &Rc<RefCell<HashMap<u32, Hosted>>>, id: u32) -> Option<webkit2gtk::WebView> {
    windows
        .borrow()
        .get(&id)
        .map(|hosted| hosted.webview.clone())
}
