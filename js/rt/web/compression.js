// WHATWG `CompressionStream`/`DecompressionStream`. `engine/boot.rs` inlines this
// fragment into `BOOTSTRAP_JS` *after* the streams fragment, because it builds on
// the `TransformStream` installed there. Compression is native: `flate2` behind
// `op_web_compress_*`. Format ids are the wire contract with
// `crates/rt-core/src/engine/ops/web/compression.rs`.
function installCompression(globalThis) {
  const ops = Deno.core.ops

  const FORMAT_IDS = { gzip: 1, deflate: 2, 'deflate-raw': 3 }
  const COMPRESS = 0
  const DECOMPRESS = 1
  const EMPTY = new Uint8Array(0)

  const finalizer = typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry((id) => ops.op_web_compress_dispose(id))
    : null

  const asBytes = (chunk) => {
    if (chunk instanceof ArrayBuffer) return new Uint8Array(chunk)
    if (ArrayBuffer.isView(chunk)) return new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength)
    if (typeof SharedArrayBuffer === 'function' && chunk instanceof SharedArrayBuffer) return new Uint8Array(chunk)
    throw new TypeError('chunk must be a BufferSource')
  }

  const formatId = (format) => {
    const id = FORMAT_IDS[String(format)]
    if (id === undefined) throw new TypeError(`'${format}' is not a supported compression format`)
    return id
  }

  const transformer = (stream) => ({
    transform(chunk, controller) {
      const output = ops.op_web_compress_write(stream.id, asBytes(chunk), false)
      if (output.length) controller.enqueue(output)
    },
    flush(controller) {
      const output = ops.op_web_compress_write(stream.id, EMPTY, true)
      if (output.length) controller.enqueue(output)
      ops.op_web_compress_dispose(stream.id)
    },
    cancel() {
      ops.op_web_compress_dispose(stream.id)
    },
  })

  class TransformStreamBase {
    constructor(mode, format) {
      this.id = ops.op_web_compress_new(mode, formatId(format))
      const transform = new TransformStream(transformer(this))
      this.readable = transform.readable
      this.writable = transform.writable
      if (finalizer) finalizer.register(this, this.id, this)
    }
  }

  class CompressionStream extends TransformStreamBase {
    constructor(format) {
      super(COMPRESS, format)
    }
  }

  class DecompressionStream extends TransformStreamBase {
    constructor(format) {
      super(DECOMPRESS, format)
    }
  }

  globalThis.CompressionStream = CompressionStream
  globalThis.DecompressionStream = DecompressionStream
}
installCompression(globalThis)
