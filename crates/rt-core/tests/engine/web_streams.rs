use super::support::run_bounded;

/// A BYOB `read(view)` transfers the caller's buffer (the view is detached) and
/// settles with a fresh view owning the moved bytes; `tee()` of a byte stream
/// yields two BYOB-capable byte branches that each get a copy.
#[test]
fn byte_stream_byob_read_and_tee() {
    run_bounded("web-byte-streams", BYTE_STREAMS_JS);
}

/// `DecompressionStream` rejects truncated and trailing input for every format.
#[test]
fn decompression_stream_rejects_bad_input() {
    run_bounded("web-decompression", DECOMPRESSION_JS);
}

const BYTE_STREAMS_JS: &str = r#"
const drain = async (readable) => {
  const reader = readable.getReader()
  const out = []
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    out.push(value)
  }
  return out
}
const join = (parts) => parts.map((part) => Array.from(part).join(',')).join('|')

const byteSource = new ReadableStream({
  type: 'bytes',
  start(controller) {
    controller.enqueue(new Uint8Array([1, 2, 3, 4]))
    controller.close()
  },
})
const byob = byteSource.getReader({ mode: 'byob' })
const view = new Uint8Array(4)
const first = await byob.read(view)
eq(view.byteLength, 0, 'the passed view is detached')
eq(view.buffer.byteLength, 0, 'the passed buffer is detached')
ok(!first.done, 'the BYOB read is not done')
eq(Array.from(first.value).join(','), '1,2,3,4', 'the BYOB read fills the view')
eq(first.value.buffer.byteLength, 4, 'the resolved view owns the data')
byob.releaseLock()

const teed = new ReadableStream({
  type: 'bytes',
  start(controller) {
    controller.enqueue(new Uint8Array([1, 2, 3]))
    controller.enqueue(new Uint8Array([4, 5]))
    controller.close()
  },
})
const [left, right] = teed.tee()
const probe = left.getReader({ mode: 'byob' })
probe.releaseLock()
eq(join(await drain(left)), '1,2,3|4,5', 'the first byte branch')
eq(join(await drain(right)), '1,2,3|4,5', 'the second byte branch')

const teed2 = new ReadableStream({
  type: 'bytes',
  start(controller) {
    controller.enqueue(new Uint8Array([9, 8, 7]))
    controller.enqueue(new Uint8Array([6, 5]))
    controller.close()
  },
})
const [b1, b2] = teed2.tee()
const r1 = b1.getReader({ mode: 'byob' })
const part = await r1.read(new Uint8Array(3))
eq(Array.from(part.value).join(','), '9,8,7', 'byte tee BYOB read')
eq(join(await drain(b2)), '9,8,7|6,5', 'the other byte branch')
"#;

const DECOMPRESSION_JS: &str = r#"
const noop = () => {}
const drain = async (readable) => {
  const reader = readable.getReader()
  const parts = []
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    parts.push(value)
  }
  return parts
}
const concat = (parts) => {
  let size = 0
  for (const part of parts) size += part.byteLength
  const out = new Uint8Array(size)
  let offset = 0
  for (const part of parts) {
    out.set(part, offset)
    offset += part.byteLength
  }
  return out
}
const compress = (format, bytes) => {
  const stream = new CompressionStream(format)
  const reading = drain(stream.readable).then(concat)
  const writer = stream.writable.getWriter()
  writer.write(bytes).then(() => writer.close()).catch(noop)
  return reading
}
const decompress = (format, bytes) => {
  const stream = new DecompressionStream(format)
  const reading = drain(stream.readable).then(concat)
  const writer = stream.writable.getWriter()
  writer.write(bytes).then(() => writer.close()).catch(noop)
  return reading.then((value) => value, (error) => error)
}
const text = 'the quick brown fox jumps over the lazy dog '.repeat(32)
const payload = utf8(text)
for (const format of ['gzip', 'deflate', 'deflate-raw']) {
  const compressed = await compress(format, payload)
  ok(compressed.byteLength > 0, format + ' produces output')
  const round = await decompress(format, compressed)
  ok(round instanceof Uint8Array && decode(round) === text, format + ' round trip')
  const truncated = await decompress(format, compressed.slice(0, compressed.length - 4))
  ok(truncated instanceof Error, format + ' truncated input errors: ' + truncated)
  const padded = new Uint8Array(compressed.length + 3)
  padded.set(compressed)
  padded[compressed.length] = 7
  padded[compressed.length + 1] = 8
  padded[compressed.length + 2] = 9
  const extra = await decompress(format, padded)
  ok(extra instanceof Error, format + ' trailing input errors: ' + extra)
}
"#;
