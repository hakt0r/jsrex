use std::net::UdpSocket;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::super::support::{free_port, run_bounded};

/// A bound UDP socket moves between runtimes with its descriptor: a datagram the
/// client sent before adoption is still in the kernel buffer afterwards, and the
/// sender's id is dead.
#[test]
fn bound_udp_socket_moves_between_runtimes() {
    let port = free_port();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let channel = format!("jsrex-udp-handoff-{}-{stamp}", std::process::id());
    let dir = std::env::temp_dir().join(format!("jsrex-engine-udp-handoff-{stamp}"));
    std::fs::create_dir_all(&dir).unwrap();
    let passed = marker(&dir, "passed");
    let ready = marker(&dir, "ready");
    let done = marker(&dir, "done");

    let source_a = format!(
        r#"
import {{ udp }} from 'rt:net'
import {{ writeFile }} from 'rt:io'

const sock = await udp.bind({{ host: '127.0.0.1', port: {port} }})
sock.pass('{channel}')
const after = await rejection(sock.send('nope', {{ host: '127.0.0.1', port: {port} }}))
ok(after instanceof Error, 'send after pass must error')
await writeFile({passed}, 'passed')
console.log('udp-handoff-a: ok')
"#,
        port = port,
        channel = channel,
        passed = js_path(&passed),
    );
    run_bounded("udp-handoff-a", &source_a);

    let client = UdpSocket::bind("127.0.0.1:0").expect("client bind");
    client
        .send_to(b"before-adoption", ("127.0.0.1", port))
        .expect("send before adoption");

    let trigger = std::thread::spawn(move || {
        let ready = marker(&dir, "ready");
        wait_for(&ready, Duration::from_secs(10));
        client
            .send_to(b"after-adoption", ("127.0.0.1", port))
            .expect("send after adoption");
    });

    let source_b = format!(
        r#"
import {{ udp }} from 'rt:net'
import {{ writeFile }} from 'rt:io'

const sock = await udp.adopt('{channel}', {{ timeout: 10000 }})
ok(sock !== null, 'adopt timed out')
const first = await sock.recv()
ok(first !== null, 'first recv returned null')
eq(decode(first[0]), 'before-adoption', 'kernel-buffered datagram')
await writeFile({ready}, 'ready')
const second = await sock.recv()
ok(second !== null, 'second recv returned null')
eq(decode(second[0]), 'after-adoption', 'datagram sent after adoption')
sock.close()
await writeFile({done}, 'done')
console.log('udp-handoff-b: ok')
"#,
        channel = channel,
        ready = js_path(&ready),
        done = js_path(&done),
    );
    run_bounded("udp-handoff-b", &source_b);

    trigger.join().expect("second datagram sender");
    assert!(done.exists(), "runtime B did not finish the handoff");
}

/// `close()` interrupts a parked `recv()`: the promise resolves `null` instead
/// of waiting for a datagram that will never come.
#[test]
fn closing_a_udp_socket_cancels_a_pending_recv() {
    let source = r#"
import { udp } from 'rt:net'

const sock = await udp.bind({ host: '127.0.0.1', port: 0 })
const pending = sock.recv()
await new Promise((r) => setTimeout(r, 20))
sock.close()
eq(await pending, null, 'pending recv must resolve null on close')
console.log('udp-close: ok')
"#;
    run_bounded("udp-close", source);
}

fn marker(dir: &std::path::Path, name: &str) -> PathBuf {
    dir.join(name)
}

fn js_path(path: &std::path::Path) -> String {
    format!("{:?}", path.to_string_lossy())
}

fn wait_for(path: &std::path::Path, timeout: Duration) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < timeout,
            "timed out waiting for {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
