use super::*;

/// contracts.md §7: a `serve()` request body is handed to the JS handler as a
/// **borrowed view over the receive arena** (arena id 1), and the handler
/// responds — no copy on the recv path.
#[test]
pub(crate) fn serve_recv_body_is_a_borrowed_arena_view() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-recvview");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("recvview.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  const body = req.bodyBytes;
  if (!(body instanceof Uint8Array)) throw new Error("request body is not a Uint8Array");
  // The receive arena is registered first, so it is arena id 1.
  if (body.buffer !== globalThis.core.arena(1)) {{
    throw new Error("request body is not a view over the receive arena");
  }}
  const text = new TextDecoder().decode(body);
  if (text !== "view-me") throw new Error("request body = " + JSON.stringify(text));
  return new Response("got:" + body.length);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handled !== 1) throw new Error("handler invocations = " + handled);
console.log("engine-recvview: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(100)))
                        .unwrap();
                    stream
                        .write_all(
                            b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 7\r\nConnection: close\r\n\r\nview-me",
                        )
                        .unwrap();
                    return read_until(&mut stream, &["got:7"], BOUND);
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("recv-view module should run cleanly");

    let response = client.join().unwrap();
    assert!(
        response.contains("got:7"),
        "unexpected response:\n{response}"
    );
}
