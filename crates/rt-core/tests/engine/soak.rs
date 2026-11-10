use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use rt_core::Runtime;

use super::support::{free_port, repo_root, wait_for_port};

const DEFAULT_CYCLES: u32 = 100;
const MAX_CYCLES: u32 = 2_000;
const CLIENT_DELAY: Duration = Duration::from_millis(500);

const SOAK_TEMPLATE: &str = r#"
import { serve, Response } from "rt:std";

const PORT = __PORT__;

const settle = async (ms) => {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    globalThis.__jsrexTick();
    await new Promise((resolve) => setTimeout(resolve, 2));
  }
};

serve({ host: "127.0.0.1", port: PORT }, () => new Response("ok"));

await settle(300);
const base = core.op("op_core_ring_stats");
await settle(__WINDOW__);
const end = core.op("op_core_ring_stats");

if (end.ready_refs !== 0) {
  throw new Error(`soak: ready_refs leaked ${base.ready_refs} -> ${end.ready_refs}`);
}
if (end.fds > base.fds + 8) {
  throw new Error(`soak: fds grew ${base.fds} -> ${end.fds}`);
}
console.log(
  `soak: ok cycles=__CYCLES__ fds=${base.fds}->${end.fds} ready_refs=${base.ready_refs}->${end.ready_refs} connections=${end.connections}`,
);
"#;

#[test]
#[ignore = "opt-in soak; run with `jsrex task soak`"]
fn soak_fd_count_stable() {
    let port = free_port();
    let cycles = soak_cycles();
    let entry = write_module(port, cycles);
    let client = std::thread::spawn(move || churn(port, cycles));
    let mut runtime = Runtime::new(repo_root());
    runtime
        .run(entry.to_str().unwrap())
        .expect("soak module should finish cleanly");
    client.join().expect("soak client thread");
}

fn soak_cycles() -> u32 {
    std::env::var("JSREX_SOAK_CYCLES")
        .ok()
        .and_then(|value| value.parse().ok())
        .map_or(DEFAULT_CYCLES, |cycles: u32| cycles.clamp(1, MAX_CYCLES))
}

fn write_module(port: u16, cycles: u32) -> PathBuf {
    let dir = std::env::temp_dir().join("jsrex-engine-soak");
    std::fs::create_dir_all(&dir).expect("create soak dir");
    let entry = dir.join("entry.mjs");
    let source = SOAK_TEMPLATE
        .replace("__PORT__", &port.to_string())
        .replace("__CYCLES__", &cycles.to_string())
        .replace("__WINDOW__", &churn_window(cycles).to_string());
    std::fs::write(&entry, source).expect("write soak module");
    entry
}

fn churn_window(cycles: u32) -> u64 {
    u64::from(cycles) * 10 + 2_000
}

fn churn(port: u16, cycles: u32) {
    wait_for_port(port, Duration::from_secs(5));
    std::thread::sleep(CLIENT_DELAY);
    for cycle in 0..cycles {
        let _ = one_cycle(port, cycle);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn one_cycle(port: u16, cycle: u32) -> std::io::Result<()> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    if cycle % 5 == 0 {
        stream.write_all(
            b"POST /abandoned HTTP/1.1\r\nHost: soak\r\nContent-Length: 100\r\n\r\nhello",
        )?;
        stream.shutdown(Shutdown::Both)?;
        return Ok(());
    }
    stream.write_all(b"GET /soak HTTP/1.1\r\nHost: soak\r\nConnection: close\r\n\r\n")?;
    let mut sink = [0u8; 256];
    while stream.read(&mut sink)? > 0 {}
    Ok(())
}
