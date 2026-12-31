use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{Incoming, Response, ServeConfig};
use rt_ring::Reactor;
use rt_signals::Signals;

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn ws_handler(_req: &rt_net::Request<'_>) -> Response {
    Response::websocket()
}

/// Run a client script against a plain echo WebSocket server until the script
/// returns, then stop the server.
fn run_echo_script(name: &str, build_source: impl FnOnce(u16) -> String) {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-ws");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join(format!("{name}.mjs"));
    let port = free_port();
    std::fs::write(&entry, build_source(port)).unwrap();

    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async move {
            let reactor = Arc::new(Reactor::new(1024).unwrap());
            let mut signals = Signals::new();
            let mut server = rt_net::serve(
                Arc::clone(&reactor),
                ServeConfig::on_port(port),
                &mut signals,
                ws_handler,
            )
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !flag.load(Ordering::SeqCst) && Instant::now() < deadline {
                server.tick(&mut signals).unwrap();
                for (cid, event) in server.take_ws_events() {
                    if let Incoming::Message(msg) = event {
                        server.ws_send(cid, &msg).unwrap();
                    }
                }
                reactor.wait(Duration::from_millis(2)).await.unwrap();
            }
        });
    });

    let mut runtime = crate::Runtime::new(&root);
    runtime
        .run(entry.to_str().unwrap())
        .expect("ws module runs");
    done.store(true, Ordering::SeqCst);
    server.join().unwrap();
}

const GUARD: &str =
    "new Promise((_, reject) => setTimeout(() => reject(new Error(\"timeout\")), 2000))";

/// The `WebSocket` JS surface, end to end: it opens a real `ws://`
/// connection through `op_net_ws_connect`, sends a text message, awaits the
/// echo via `recv()` (a promise fed by the native recv op), and closes.
#[test]
fn engine_websocket_round_trips_a_message() {
    run_echo_script("round_trip", |port| {
        format!(
            r#"
import {{ WebSocket }} from "rt:std";

const ws = new WebSocket("ws://127.0.0.1:{port}/");
const run = async () => {{
  await ws.ready;
  await ws.send("hello");
  const frame = await ws.recv();
  if (frame.type !== "text" || frame.data !== "hello") {{
    throw new Error("echo mismatch: " + JSON.stringify(frame));
  }}
  await ws.close(1000, "bye");
}};
await Promise.race([run(), {GUARD}]);
console.log("engine-ws: ok");
"#
        )
    });
}

/// A pending `recv()` must not block a concurrent `send()`: both directions of
/// a full-duplex WebSocket are independent.
#[test]
fn engine_websocket_sends_while_a_receive_is_pending() {
    run_echo_script("full_duplex", |port| {
        format!(
            r#"
import {{ WebSocket }} from "rt:std";

const ws = new WebSocket("ws://127.0.0.1:{port}/");
const run = async () => {{
  await ws.ready;
  const first = ws.recv();
  await ws.send("one");
  const got = await first;
  if (got.type !== "text" || got.data !== "one") {{
    throw new Error("first echo mismatch: " + JSON.stringify(got));
  }}
  const second = ws.recv();
  await ws.send("two");
  const next = await second;
  if (next.type !== "text" || next.data !== "two") {{
    throw new Error("second echo mismatch: " + JSON.stringify(next));
  }}
  await ws.close(1000, "bye");
}};
await Promise.race([run(), {GUARD}]);
console.log("engine-ws: full-duplex ok");
"#
        )
    });
}
