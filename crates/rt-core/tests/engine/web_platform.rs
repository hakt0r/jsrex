use super::support::run_bounded;

/// The Web-platform globals added after the first Web API wave: a real
/// `EventTarget`, `URL.canParse`/`URL.parse`, `URLPattern`, `ReadableStream`
/// `tee`/`from`, and `CompressionStream`/`DecompressionStream`. Each test boots
/// the real engine, so this also proves the new boot fragments install cleanly
/// and interoperate with the runtime (`core.op` for compression).
#[test]
fn event_target_and_custom_event() {
    run_bounded("web-events", EVENTS_JS);
}

#[test]
fn url_can_parse_and_url_pattern() {
    run_bounded("web-url-pattern", URL_PATTERN_JS);
}

#[test]
fn navigator_and_performance_observer() {
    run_bounded("web-navigator-observer", NAVIGATOR_OBSERVER_JS);
}

#[test]
fn streams_tee_and_from() {
    run_bounded("web-streams-tee", TEE_JS);
}

#[test]
fn compression_stream_round_trips() {
    run_bounded("web-compression", COMPRESSION_JS);
}

#[test]
fn image_bitmap_decodes_png() {
    run_bounded("web-image-bitmap", IMAGE_BITMAP_JS);
}

const EVENTS_JS: &str = r#"
const target = new EventTarget()
const seen = []
target.addEventListener("ping", (event) => seen.push([event.type, event.target === target]))
target.dispatchEvent(new Event("ping"))
eq(seen.length, 1, "EventTarget listener fires")
ok(seen[0][1], "event.target is the dispatch target")

let detail = null
target.addEventListener("greet", (event) => (detail = event.detail))
target.dispatchEvent(new CustomEvent("greet", { detail: { n: 3 } }))
eq(detail.n, 3, "CustomEvent.detail")

let once = 0
target.addEventListener("once", () => once++, { once: true })
target.dispatchEvent(new Event("once"))
target.dispatchEvent(new Event("once"))
eq(once, 1, "once listener fires exactly once")

const ac = new AbortController()
let aborted = false
ac.signal.addEventListener("abort", () => (aborted = true))
ac.abort()
eq(aborted, true, "AbortSignal fires abort through EventTarget")
ok(ac.signal instanceof EventTarget, "AbortSignal is an EventTarget")
ok(ac.signal.reason instanceof DOMException, "default abort reason is a DOMException")
"#;

const URL_PATTERN_JS: &str = r#"
ok(URL.canParse("https://example.com/a"), "URL.canParse accepts an absolute URL")
eq(URL.canParse("not a url"), false, "URL.canParse rejects garbage")
ok(URL.parse("https://example.com/a") instanceof URL, "URL.parse returns a URL")
eq(URL.parse("not a url"), null, "URL.parse returns null on failure")
ok(URL.canParse("/a", "https://example.com"), "URL.canParse resolves against a base")

const pattern = new URLPattern({ pathname: "/books/:id" })
ok(pattern.test("https://example.com/books/42"), "URLPattern.test matches")
eq(pattern.exec("https://example.com/books/42").pathname.groups.id, "42", "URLPattern named group")
eq(pattern.test("https://example.com/authors/42"), false, "URLPattern.test rejects a miss")

const glob = new URLPattern({ pathname: "/static/*" })
ok(glob.test("https://example.com/static/app.js"), "URLPattern wildcard matches")

const ipv6 = new URLPattern({ hostname: "*" })
ok(ipv6.test("http://[::1]/anything"), "a wildcard hostname matches an IPv6 literal URL")
const ipv6Group = new URLPattern({ hostname: ":host" })
eq(ipv6Group.exec("http://[::1]/x").hostname.groups.host, "[::1]", "a hostname group captures the IPv6 literal")
"#;

const NAVIGATOR_OBSERVER_JS: &str = r#"
ok(typeof navigator.language === "string" && navigator.language.length > 0, "navigator.language")
ok(Array.isArray(navigator.languages) && navigator.languages[0] === navigator.language, "navigator.languages")
eq(typeof navigator.platform, "string", "navigator.platform")
eq(navigator.onLine, true, "navigator.onLine")
ok(navigator.hardwareConcurrency >= 1, "navigator.hardwareConcurrency")

const observed = []
const observer = new PerformanceObserver((list) => {
  for (const entry of list.getEntries()) observed.push(entry)
})
observer.observe({ entryTypes: ["mark", "measure"] })
performance.mark("po-start")
performance.measure("po-span", "po-start")
await Promise.resolve()
eq(observed.length, 2, "PerformanceObserver sees the mark and the measure")
eq(observed[0].entryType, "mark", "the first entry is the mark")
ok(observed[0] instanceof PerformanceEntry, "entries are PerformanceEntry instances")
eq(observed[1].name, "po-span", "the measure entry keeps its name")
eq(typeof observed[1].duration, "number", "the measure entry has a duration")
observer.disconnect()
performance.mark("po-after")
await Promise.resolve()
eq(observed.length, 2, "disconnect stops delivery")
"#;

const TEE_JS: &str = r#"
const concat = (chunks) => {
  const total = chunks.reduce((n, chunk) => n + chunk.length, 0)
  const out = new Uint8Array(total)
  let offset = 0
  for (const chunk of chunks) {
    out.set(chunk, offset)
    offset += chunk.length
  }
  return out
}
const collect = async (stream) => {
  const chunks = []
  for await (const chunk of stream) chunks.push(chunk)
  return chunks
}

const [left, right] = ReadableStream.from([1, 2, 3]).tee()
const [l, r] = await Promise.all([collect(left), collect(right)])
eq(l.join(","), "1,2,3", "tee first branch receives every value")
eq(r.join(","), "1,2,3", "tee second branch receives every value")

const asyncIterable = (async function* () {
  yield utf8("ab")
  yield utf8("cd")
})()
eq(decode(concat(await collect(ReadableStream.from(asyncIterable)))), "abcd", "ReadableStream.from drains an async iterable")
"#;

const IMAGE_BITMAP_JS: &str = r#"
const bytes = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR42mP4z8DwHwyBNBAw/AcAR8oI+FuapL4AAAAASUVORK5CYII="), (c) => c.charCodeAt(0))
const blob = new Blob([bytes], { type: "image/png" })
const bitmap = await createImageBitmap(blob)
eq(bitmap.width, 2, "createImageBitmap width")
eq(bitmap.height, 2, "createImageBitmap height")
eq(bitmap.closed, false, "a fresh bitmap is open")
eq(bitmap[Symbol.toStringTag], "ImageBitmap", "toStringTag")

const copy = await createImageBitmap(bitmap)
eq(copy.width, 2, "clone keeps the width")
ok(copy !== bitmap, "clone is a distinct object")

bitmap.close()
bitmap.close()
eq(bitmap.closed, true, "close is idempotent")
eq(bitmap.width, 0, "a closed bitmap has zero width")

const invalid = await rejection(createImageBitmap(new Blob([utf8("nope")], { type: "image/png" })))
ok(invalid instanceof Error, "unsupported bytes reject with an Error")

const closed = await rejection(createImageBitmap(bitmap))
eq(closed.name, "InvalidStateError", "cloning a closed bitmap rejects")

const wrongType = await rejection(createImageBitmap(new Blob([bytes], { type: "image/gif" })))
ok(wrongType instanceof TypeError, "an unsupported Blob type rejects with TypeError")

const badSource = await rejection(createImageBitmap("not a blob"))
ok(badSource instanceof TypeError, "a non-Blob source rejects with TypeError")
"#;

const COMPRESSION_JS: &str = r#"
const concat = (chunks) => {
  const total = chunks.reduce((n, chunk) => n + chunk.length, 0)
  const out = new Uint8Array(total)
  let offset = 0
  for (const chunk of chunks) {
    out.set(chunk, offset)
    offset += chunk.length
  }
  return out
}
const readAll = async (stream) => {
  const chunks = []
  for await (const chunk of stream) chunks.push(chunk)
  return concat(chunks)
}
const roundTrip = async (format) => {
  const body = utf8("hello compression, jsrex")
  const compressed = new Blob([body]).stream().pipeThrough(new CompressionStream(format))
  return decode(await readAll(compressed.pipeThrough(new DecompressionStream(format))))
}

eq(await roundTrip("gzip"), "hello compression, jsrex", "gzip round trip")
eq(await roundTrip("deflate"), "hello compression, jsrex", "deflate round trip")
eq(await roundTrip("deflate-raw"), "hello compression, jsrex", "deflate-raw round trip")

const gzipBytes = await readAll(new Blob([utf8("x")]).stream().pipeThrough(new CompressionStream("gzip")))
eq(gzipBytes[0], 0x1f, "gzip stream starts with the magic byte")
eq(gzipBytes[1], 0x8b, "gzip stream carries the second magic byte")
"#;
