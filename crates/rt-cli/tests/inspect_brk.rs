//! Exercise `--inspect-brk` against a real CDP client: the runtime starts, the
//! debugger pauses before the entry module, `Runtime.runIfWaitingForDebugger`
//! plus `Debugger.resume` let it proceed, and the entry module then runs.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rt_core::net::{accept_key, encode_frame, parse_frame, OP_TEXT};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn free_port() -> u16 {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static ISSUED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let issued = ISSUED.get_or_init(|| Mutex::new(HashSet::new()));
    loop {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a free port");
        let port = listener.local_addr().expect("local addr").port();
        if issued.lock().expect("issued port set").insert(port) {
            return port;
        }
    }
}

#[test]
fn inspect_brk_pauses_before_the_entry_module() {
    let dir = std::env::temp_dir().join("jsrex-inspect-brk");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let marker = dir.join("ran.marker");
    let _ = std::fs::remove_file(&marker);
    let entry = dir.join("entry.mjs");
    std::fs::write(
        &entry,
        format!(
            "import {{ writeFile }} from 'rt:std';\nawait writeFile({}, 'ran');\nconsole.log('ENTRY-RAN');\n",
            js_string(&marker.to_string_lossy())
        ),
    )
    .expect("write the entry module");

    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(repo_root())
        .arg(format!("--inspect-brk=127.0.0.1:{port}"))
        .arg("run")
        .arg(&entry)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn jsrex --inspect-brk");

    wait_for_endpoint(port);
    let mut cdp = Cdp::connect(port);
    cdp.send(r#"{"id":1,"method":"Debugger.enable"}"#);
    cdp.send(r#"{"id":2,"method":"Runtime.runIfWaitingForDebugger"}"#);
    let paused = cdp.recv_method("Debugger.paused");
    assert!(
        paused.contains("Debugger.paused"),
        "unexpected frame: {paused}"
    );
    assert!(
        !marker.exists(),
        "the entry module ran before the debugger resumed"
    );

    cdp.send(r#"{"id":3,"method":"Debugger.resume"}"#);

    let output = wait_output(child);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "jsrex exited with failure: {stderr}"
    );
    assert!(
        marker.exists(),
        "the entry module never ran after resume: {stderr}"
    );
}

/// Poll `GET /json` until the inspector's HTTP endpoint answers.
fn wait_for_endpoint(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if try_json(port).is_some_and(|body| body.contains("webSocketDebuggerUrl")) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("inspector endpoint on {port} never came up");
}

fn try_json(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .write_all(b"GET /json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut body = Vec::new();
    stream.read_to_end(&mut body).ok()?;
    Some(String::from_utf8_lossy(&body).into_owned())
}

/// A bounded `wait_with_output`: a hung `--inspect-brk` must fail the test
/// instead of blocking it forever.
fn wait_output(child: Child) -> std::process::Output {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait_with_output());
    });
    match receiver.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => panic!("waiting for jsrex failed: {error}"),
        Err(_) => panic!("jsrex --inspect-brk did not exit"),
    }
}

/// A minimal CDP client over the inspector's WebSocket.
struct Cdp {
    stream: TcpStream,
    buffer: Vec<u8>,
    mask: [u8; 4],
}

impl Cdp {
    fn connect(port: u16) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to the inspector");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set read timeout");
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let request = format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .expect("send handshake");
        let head = read_head(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101 "), "no upgrade:\n{head}");
        let expected = format!("sec-websocket-accept: {}", accept_key(key));
        assert!(
            head.to_ascii_lowercase()
                .contains(&expected.to_ascii_lowercase()),
            "wrong accept key:\n{head}"
        );
        Self {
            stream,
            buffer: Vec::new(),
            mask: [0x11, 0x22, 0x33, 0x44],
        }
    }

    fn send(&mut self, text: &str) {
        let frame = encode_frame(OP_TEXT, true, text.as_bytes(), Some(self.mask));
        self.stream.write_all(&frame).expect("send a CDP frame");
    }

    fn recv(&mut self) -> String {
        loop {
            if let Some((frame, used)) =
                parse_frame(&self.buffer, false).expect("parse a server frame")
            {
                self.buffer.drain(..used);
                if frame.opcode == OP_TEXT {
                    return String::from_utf8_lossy(&frame.payload).into_owned();
                }
                continue;
            }
            let mut chunk = [0u8; 8192];
            let read = self.stream.read(&mut chunk).expect("read a CDP frame");
            assert!(read > 0, "the inspector closed the connection");
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }

    fn recv_method(&mut self, method: &str) -> String {
        let needle = format!("\"method\":\"{method}\"");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let message = self.recv();
            if message.contains(&needle) {
                return message;
            }
            assert!(Instant::now() < deadline, "never received {method}");
        }
    }
}

/// Read the WS handshake head one byte at a time, so no frame that follows it in
/// the same TCP read is dropped.
fn read_head(stream: &mut TcpStream) -> String {
    let mut buffer = Vec::new();
    let mut byte = [0u8; 1];
    while !buffer.windows(4).any(|w| w == b"\r\n\r\n") {
        let read = stream.read(&mut byte).expect("read the handshake");
        assert!(read > 0, "the inspector closed during the handshake");
        buffer.push(byte[0]);
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

fn js_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}
