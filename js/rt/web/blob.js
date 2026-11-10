// `Blob` / `File`, installed at boot by `engine/boot.rs`. Lightweight: parts are
// normalized to `Uint8Array` chunks lazily, `slice`/`text`/`arrayBuffer`/`stream`
// are supported. `.stream()` builds a `ReadableStream` at call time.
function installBlob(globalThis) {
  const encoder = new TextEncoder()
  const decoder = new TextDecoder()

  const toChunk = (part) => {
    if (typeof part === 'string') return [encoder.encode(part)]
    if (part instanceof Blob) return part._chunks
    if (part instanceof ArrayBuffer) return [new Uint8Array(part)]
    if (ArrayBuffer.isView(part)) return [new Uint8Array(part.buffer, part.byteOffset, part.byteLength)]
    throw new TypeError('Blob parts must be strings, Blobs or BufferSources')
  }

  const normalizeParts = (parts) => {
    const chunks = []
    for (const part of parts) for (const chunk of toChunk(part)) chunks.push(chunk)
    return chunks
  }

  const normalizeType = (type) => {
    const text = String(type ?? '')
    return /^[\x20-\x7e]*$/.test(text) ? text.toLowerCase() : ''
  }

  const totalLength = (chunks) => chunks.reduce((sum, chunk) => sum + chunk.length, 0)

  class Blob {
    constructor(parts = [], options = {}) {
      this._chunks = normalizeParts(parts)
      this._size = totalLength(this._chunks)
      this._type = normalizeType(options.type)
    }

    get size() {
      return this._size
    }

    get type() {
      return this._type
    }

    get parts() {
      return this._chunks.slice()
    }

    slice(start = 0, end = this._size, type = '') {
      const begin = start < 0 ? Math.max(this._size + start, 0) : Math.min(start, this._size)
      const stop = end < 0 ? Math.max(this._size + end, 0) : Math.min(end, this._size)
      return new Blob([copyRange(this._chunks, begin, Math.max(stop - begin, 0))], { type })
    }

    async arrayBuffer() {
      const out = new Uint8Array(this._size)
      let offset = 0
      for (const chunk of this._chunks) {
        out.set(chunk, offset)
        offset += chunk.length
      }
      return out.buffer
    }

    async text() {
      return decoder.decode(await this.arrayBuffer())
    }

    stream() {
      const chunks = this._chunks
      return new globalThis.ReadableStream({
        start(controller) {
          for (const chunk of chunks) controller.enqueue(chunk)
          controller.close()
        },
      })
    }
  }

  const copyRange = (chunks, start, length) => {
    const out = new Uint8Array(length)
    let cursor = 0
    let written = 0
    for (const chunk of chunks) {
      const next = cursor + chunk.length
      if (next > start && written < length) {
        const from = Math.max(start - cursor, 0)
        const take = Math.min(chunk.length - from, length - written)
        out.set(chunk.subarray(from, from + take), written)
        written += take
      }
      cursor = next
      if (written >= length) break
    }
    return out
  }

  class File extends Blob {
    constructor(parts = [], name = '', options = {}) {
      super(parts, options)
      this.name = String(name)
      this.lastModified = options.lastModified ?? Date.now()
    }
  }

  globalThis.Blob = Blob
  globalThis.File = File
}
installBlob(globalThis)
