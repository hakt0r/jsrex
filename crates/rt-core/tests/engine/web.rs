use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use super::support::{free_port, run_bounded};

/// The non-crypto Web globals installed at boot. Each test boots the real engine
/// and runs one module to completion; a failed assertion throws and fails the
/// test. Every invocation is bounded so a regression that hangs the loop fails
/// fast. `crypto.subtle` has its own module (`web_crypto.rs`).
#[test]
fn web_globals_behave() {
    run_bounded("web-globals", GLOBALS_JS);
}

#[test]
fn form_data_and_body_readers() {
    run_bounded("web-form", FORM_JS);
}

#[test]
fn event_source_client() {
    let port = free_port();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = [0u8; 2048];
        let _ = stream.read(&mut request);
        let body =
            "event: greeting\r\ndata: hello\r\ndata: world\r\n\r\nid: 7\r\ndata: bye\r\n\r\n";
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body.as_bytes());
    });
    let source = format!(
        r#"
import {{ EventSource }} from "rt:net"

const source = new EventSource("http://127.0.0.1:{port}/events")
const received = []
for await (const event of source) received.push(event)
eq(received.length, 2, "EventSource yields each event")
eq(received[0].type, "greeting", "EventSource event type")
eq(received[0].data, "hello\nworld", "EventSource joins multi-line data")
eq(received[1].data, "bye", "EventSource second event")
eq(received[1].lastEventId, "7", "EventSource lastEventId")
"#,
        port = port,
    );
    run_bounded("web-event-source", &source);
    server.join().unwrap();
}

#[test]
fn url_parsing_and_search_params() {
    run_bounded("web-url", URL_JS);
}

#[test]
fn dom_exception_shape() {
    run_bounded("web-domexception", DOM_EXCEPTION_JS);
}

#[test]
fn blob_and_file() {
    run_bounded("web-blob", BLOB_JS);
}

#[test]
fn file_reader_and_object_url() {
    run_bounded("web-file-reader", FILE_READER_JS);
}

#[test]
fn streams_pipe_round_trip() {
    run_bounded("web-streams", STREAMS_JS);
}

#[test]
fn random_uuid_matches_v4_shape() {
    run_bounded("web-uuid", UUID_JS);
}

const GLOBALS_JS: &str = r#"
const fill = new Uint8Array(32)
ok(crypto.getRandomValues(fill) === fill, "getRandomValues returns its argument")
ok(fill.some((byte) => byte !== 0), "getRandomValues filled the array")

eq(hex(await crypto.subtle.digest("SHA-256", utf8("abc"))), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "SHA-256(abc)")
eq(hex(await crypto.subtle.digest("SHA-256", utf8(""))), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "SHA-256(empty)")
eq(hex(await crypto.subtle.digest("SHA-1", utf8("abc"))), "a9993e364706816aba3e25717850c26c9cd0d89d", "SHA-1(abc)")
eq(hex(await crypto.subtle.digest("SHA-384", utf8("abc"))), "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7", "SHA-384(abc)")
eq(hex(await crypto.subtle.digest("SHA-512", utf8("abc"))), "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f", "SHA-512(abc)")
eq(hex(await crypto.subtle.digest({ name: "sha-256" }, utf8("abc"))), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "digest accepts an algorithm object")
const badDigest = await rejection(crypto.subtle.digest("MD5", utf8("x")))
ok(badDigest instanceof DOMException && badDigest.name === "NotSupportedError", "digest rejects unsupported algorithms")

eq(btoa("foobar"), "Zm9vYmFy", "btoa(foobar)")
eq(btoa("hello world"), "aGVsbG8gd29ybGQ=", "btoa with padding")
eq(atob("Zm9vYmFy"), "foobar", "atob(Zm9vYmFy)")
eq(atob(btoa("caf\u00e9 \u00ff")), "caf\u00e9 \u00ff", "atob(btoa(x)) round-trip")

const source = {
  id: 7,
  when: new Date(0),
  map: new Map([["bytes", new Uint8Array([1, 2, 3])]]),
  set: new Set([1, 2, 3]),
  nested: { list: [new Int32Array([9, 8, 7])] },
}
const copy = structuredClone(source)
ok(copy !== source, "structuredClone returns a new object")
ok(copy.nested !== source.nested, "structuredClone is deep")
ok(copy.when instanceof Date && copy.when.getTime() === 0, "structuredClone Date")
ok(copy.map.get("bytes") instanceof Uint8Array, "structuredClone Map value type")
eq(Array.from(copy.map.get("bytes")).join(","), "1,2,3", "structuredClone Map bytes")
ok(copy.set.has(2) && copy.set.size === 3, "structuredClone Set")
eq(Array.from(copy.nested.list[0]).join(","), "9,8,7", "structuredClone typed array")
copy.nested.list[0][0] = 0
eq(source.nested.list[0][0], 9, "structuredClone is copy-isolated")
const cycle = { name: "c" }
cycle.self = cycle
eq(structuredClone(cycle).self.name, "c", "structuredClone preserves cycles")

const t0 = performance.now()
let spin = 0
for (let i = 0; i < 200000; i++) spin += i
ok(performance.now() >= t0, "performance.now is monotonic")
ok(typeof performance.timeOrigin === "number" && performance.timeOrigin > 0, "performance.timeOrigin")
performance.mark("start")
performance.measure("span", "start")
ok(performance.getEntriesByName("span").length === 1, "performance.measure records an entry")

const ac = new AbortController()
let fired = 0
const onAbort = () => fired++
ac.signal.addEventListener("abort", onAbort)
ac.signal.addEventListener("abort", () => fired++)
ac.abort("stop")
await Promise.resolve()
eq(fired, 2, "AbortSignal listeners fire")
ok(ac.signal.aborted, "AbortSignal.aborted")
eq(ac.signal.reason, "stop", "AbortSignal.reason")
ac.abort("again")
await Promise.resolve()
eq(fired, 2, "abort fires once")
ac.signal.removeEventListener("abort", onAbort)
let late = 0
ac.signal.addEventListener("abort", () => late++)
await Promise.resolve()
eq(late, 0, "a listener added after abort does not fire")
ok(ac.signal instanceof EventTarget, "AbortSignal is an EventTarget")
"#;

const FORM_JS: &str = r#"
import { Request, Response } from "rt:net"

const form = new FormData()
form.append("a", "1")
form.append("b", "two")
form.append("a", "3")
eq(form.get("a"), "1", "FormData.get returns the first value")
eq(form.getAll("a").join(","), "1,3", "FormData.getAll")
ok(form.has("b"), "FormData.has")
form.set("a", "9")
eq(form.getAll("a").join(","), "9", "FormData.set replaces existing")
eq([...form.keys()].join(","), "a,b", "FormData.keys order")
form.delete("b")
ok(!form.has("b"), "FormData.delete")

const urlencoded = new Request("http://x/form", {
  method: "POST",
  headers: { "content-type": "application/x-www-form-urlencoded" },
  body: "name=zed&city=oslo&name=again&empty=",
})
const parsed = await urlencoded.formData()
eq(parsed.get("city"), "oslo", "urlencoded field")
eq(parsed.getAll("name").join(","), "zed,again", "urlencoded repeats")
eq(parsed.get("empty"), "", "urlencoded empty value")

const boundary = "----jsrexboundary"
const body = `--${boundary}\r\nContent-Disposition: form-data; name="field"\r\n\r\nvalue\r\n--${boundary}\r\nContent-Disposition: form-data; name="upload"; filename="a.txt"\r\nContent-Type: text/plain\r\n\r\nhello world\r\n--${boundary}--\r\n`
const multipart = new Request("http://x/upload", {
  method: "POST",
  headers: { "content-type": `multipart/form-data; boundary=${boundary}` },
  body,
})
const mform = await multipart.formData()
eq(mform.get("field"), "value", "multipart text field")
const upload = mform.get("upload")
ok(upload instanceof File && upload.name === "a.txt", "multipart file name")
eq(upload.type, "text/plain", "multipart file type")
eq(await upload.text(), "hello world", "multipart file body")

const response = new Response("hello", { headers: { "content-type": "text/plain" } })
eq((await response.bytes()).length, 5, "Response.bytes")
eq((await response.arrayBuffer()).byteLength, 5, "Response.arrayBuffer")
eq(await response.text(), "hello", "Response.text")
const blob = await response.blob()
eq(blob.type, "text/plain", "Response.blob type")
eq(await blob.text(), "hello", "Response.blob text")
"#;

const URL_JS: &str = r##"
const url = new URL("https://user:pass@example.com:8080/a/b?x=1&y=2#frag")
eq(url.protocol, "https:", "URL.protocol")
eq(url.hostname, "example.com", "URL.hostname")
eq(url.port, "8080", "URL.port")
eq(url.pathname, "/a/b", "URL.pathname")
eq(url.search, "?x=1&y=2", "URL.search")
eq(url.hash, "#frag", "URL.hash")
eq(url.origin, "https://example.com:8080", "URL.origin")
eq(url.searchParams.get("x"), "1", "URL.searchParams.get")
url.searchParams.set("x", "9")
eq(url.search, "?x=9&y=2", "searchParams mutation reflects into search")
eq(String(url), "https://user:pass@example.com:8080/a/b?x=9&y=2#frag", "URL.toString")

eq(new URL("https://example.com").href, "https://example.com/", "bare host gets a trailing slash")
eq(new URL("https://example.com:443/").href, "https://example.com/", "default port is dropped")
eq(new URL("../c", "https://example.com/a/b/").href, "https://example.com/a/c", "relative path resolution")
eq(new URL("/root", "https://example.com/a/b").href, "https://example.com/root", "absolute path resolution")
eq(new URL("?a=1", "https://example.com/x").href, "https://example.com/x?a=1", "query resolution")
eq(new URL("#z", "https://example.com/x").href, "https://example.com/x#z", "fragment resolution")
eq(new URL("//other.com/p", "https://example.com/x").href, "https://other.com/p", "protocol-relative resolution")
eq(new URL("b", "https://example.com/a/").href, "https://example.com/a/b", "sibling path resolution")
ok(throwsSync(() => new URL("/x")), "a relative URL without a base throws")

const params = new URLSearchParams({ a: "1", b: "2" })
eq(params.toString(), "a=1&b=2", "URLSearchParams from object")
params.append("a", "3")
eq(params.getAll("a").join(","), "1,3", "URLSearchParams.getAll")
params.delete("b")
eq(params.has("b"), false, "URLSearchParams.delete")
eq(new URLSearchParams("a=hello+world&b=%20").get("a"), "hello world", "URLSearchParams decodes + as space")
eq([...new URLSearchParams("c=3&a=1")].map(([k, v]) => k + v).join("|"), "c3|a1", "URLSearchParams iterates in order")
"##;

const DOM_EXCEPTION_JS: &str = r#"
const error = new DOMException("boom", "NotSupportedError")
eq(error.name, "NotSupportedError", "DOMException.name")
eq(error.message, "boom", "DOMException.message")
eq(error.code, 9, "DOMException.code")
ok(error instanceof Error, "DOMException extends Error")
eq(new DOMException("nope").name, "Error", "DOMException default name")
eq(new DOMException("x", "AbortError").code, 20, "AbortError code")
"#;

const BLOB_JS: &str = r#"
const blob = new Blob(["hello ", "world"], { type: "text/plain" })
eq(blob.size, 11, "Blob.size")
eq(blob.type, "text/plain", "Blob.type")
eq(await blob.text(), "hello world", "Blob.text")
ok((await blob.arrayBuffer()).byteLength === 11, "Blob.arrayBuffer")
eq(await blob.slice(0, 5).text(), "hello", "Blob.slice")
ok(blob.parts.length === 2, "Blob.parts")
eq(new Blob([new Uint8Array([1, 2, 3])]).size, 3, "Blob from a BufferSource")
const reader = blob.stream().getReader()
const seen = []
for (;;) {
  const { value, done } = await reader.read()
  if (done) break
  seen.push(decode(value))
}
eq(seen.join(""), "hello world", "Blob.stream")
const file = new File(["x"], "a.txt", { type: "text/plain", lastModified: 5 })
eq(file.name, "a.txt", "File.name")
eq(file.lastModified, 5, "File.lastModified")
ok(file instanceof Blob, "File extends Blob")
"#;

const FILE_READER_JS: &str = r#"
const blob = new Blob(["hello world"], { type: "text/plain" })

const url = URL.createObjectURL(blob)
ok(url.startsWith("blob:jsrex/"), "createObjectURL returns a blob: URL")
eq(new URL(url).protocol, "blob:", "the blob URL parses")
URL.revokeObjectURL(url)

const asBuffer = await new Promise((resolve) => {
  const reader = new FileReader()
  reader.onload = () => resolve(reader.result)
  reader.readAsArrayBuffer(blob)
})
eq(asBuffer.byteLength, 11, "readAsArrayBuffer fills result")

const asText = await new Promise((resolve) => {
  const reader = new FileReader()
  reader.addEventListener("load", () => resolve(reader.result))
  reader.readAsText(blob)
})
eq(asText, "hello world", "readAsText decodes the bytes")

const asDataUrl = await new Promise((resolve) => {
  const reader = new FileReader()
  reader.onloadend = () => resolve(reader.result)
  reader.readAsDataURL(blob)
})
ok(asDataUrl.startsWith("data:text/plain;base64,"), "readAsDataURL prefixes the media type")
eq(atob(asDataUrl.split(",")[1]), "hello world", "readAsDataURL payload")

const events = await new Promise((resolve) => {
  const reader = new FileReader()
  const seen = []
  reader.addEventListener("load", () => seen.push("load"))
  reader.addEventListener("loadend", () => { seen.push("loadend"); resolve(seen.join(",")) })
  reader.readAsText(blob)
})
eq(events, "load,loadend", "load fires before loadend")

eq(new FileReader().readyState, FileReader.EMPTY, "readyState starts EMPTY")
ok(throwsSync(() => new FileReader().readAsArrayBuffer("nope")), "readAs* requires a Blob")
"#;

const UUID_JS: &str = r##"
const uuid = crypto.randomUUID()
ok(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(uuid), `randomUUID shape: ${uuid}`)
ok(crypto.randomUUID() !== uuid, "randomUUID differs per call")
"##;

const STREAMS_JS: &str = r#"
const chunks = []
const source = new ReadableStream({
  start(controller) {
    controller.enqueue("hello")
    controller.enqueue(" ")
    controller.enqueue("world")
    controller.close()
  },
})
await source.pipeTo(new WritableStream({ write(chunk) { chunks.push(chunk) } }))
eq(chunks.join(""), "hello world", "ReadableStream.pipeTo(WritableStream)")

const pulled = []
const pullStream = new ReadableStream({
  pull(controller) {
    pulled.push(controller.desiredSize)
    if (pulled.length >= 3) controller.close()
    else controller.enqueue(pulled.length)
  },
})
const reader = pullStream.getReader()
const seen = []
for (;;) {
  const { value, done } = await reader.read()
  if (done) break
  seen.push(value)
}
eq(seen.join(","), "1,2", "pull-driven reads")
reader.releaseLock()

const upper = new TransformStream({ transform(chunk, controller) { controller.enqueue(String(chunk).toUpperCase()) } })
const out = []
const collected = upper.readable.pipeTo(new WritableStream({ write(chunk) { out.push(chunk) } }))
const writer = upper.writable.getWriter()
await writer.write("a")
await writer.write("b")
await writer.close()
await collected
eq(out.join(""), "AB", "TransformStream")
"#;
