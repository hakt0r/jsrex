use super::*;

/// GET a path and return (head, body) once the server closes (`Connection: close`).
pub(crate) fn http_get(port: u16, path: &str) -> (String, Vec<u8>) {
    let start = Instant::now();
    loop {
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
            s.set_read_timeout(Some(BOUND)).unwrap();
            s.write_all(
                format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
            )
            .unwrap();
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let split = buf
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|p| p + 4)
                .unwrap_or(buf.len());
            let head = String::from_utf8_lossy(&buf[..split]).into_owned();
            return (head, buf[split..].to_vec());
        }
        if start.elapsed() > BOUND {
            panic!("client connect failed");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}


/// Run a `serve()` module whose handler is `handler_js` until it has answered
/// one GET (then keep ticking through a short flush grace), bounded by [`BOUND`],
/// while a client performs that GET. Returns (head, body).
pub(crate) fn serve_and_get(tag: &str, port: u16, handler_js: &str) -> (String, Vec<u8>) {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");
    let source = format!(
        r#"
import {{ serve, file, Response }} from "rt:std";

const start = Date.now();
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  if (handledAt === 0) handledAt = Date.now();
  return ({handler});
}});
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handledAt !== 0 && Date.now() - handledAt > 250) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handledAt === 0) throw new Error("handler never ran");
console.log("engine-{tag}: done");
"#,
        port = port,
        tag = tag,
        handler = handler_js,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || http_get(port, "/payload"));
    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap()).expect("serve module runs");
    client.join().unwrap()
}
