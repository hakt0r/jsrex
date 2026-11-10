// `FileReader`, installed at boot by `engine/boot.rs` after `blob.js`. Reads a
// `Blob`/`File` wholly into memory — an `ArrayBuffer`, text, or a `data:` URL —
// and reports through `load`/`error`/`loadend` (it is an `EventTarget`). The read
// is asynchronous: `result` lands on a later task, never before `readAs*` returns.
function installFileReader(globalThis) {
  const EMPTY = 0
  const LOADING = 1
  const DONE = 2
  const BINARY_CHUNK = 0x8000

  const binary = (bytes) => {
    let out = ''
    for (let i = 0; i < bytes.length; i += BINARY_CHUNK) {
      out += String.fromCharCode(...bytes.subarray(i, i + BINARY_CHUNK))
    }
    return out
  }

  const as_data_url = (blob, buffer) =>
    `data:${blob.type || 'application/octet-stream'};base64,${globalThis.btoa(binary(new Uint8Array(buffer)))}`

  const as_text = (buffer, encoding) => new globalThis.TextDecoder(encoding).decode(buffer)

  const set_handler = (reader, field, type, handler) => {
    if (reader[field] !== null) reader.removeEventListener(type, reader[field])
    reader[field] = typeof handler === 'function' ? handler : null
    if (reader[field] !== null) reader.addEventListener(type, reader[field])
  }

  class FileReader extends globalThis.EventTarget {
    constructor() {
      super()
      this._result = null
      this._error = null
      this._readyState = EMPTY
      this._onload = null
      this._onerror = null
      this._onloadend = null
    }

    get result() {
      return this._result
    }

    get error() {
      return this._error
    }

    get readyState() {
      return this._readyState
    }

    get onload() {
      return this._onload
    }

    set onload(handler) {
      set_handler(this, '_onload', 'load', handler)
    }

    get onerror() {
      return this._onerror
    }

    set onerror(handler) {
      set_handler(this, '_onerror', 'error', handler)
    }

    get onloadend() {
      return this._onloadend
    }

    set onloadend(handler) {
      set_handler(this, '_onloadend', 'loadend', handler)
    }

    readAsArrayBuffer(blob) {
      this._read(blob, (buffer) => buffer)
    }

    readAsText(blob, encoding = 'utf-8') {
      this._read(blob, (buffer) => as_text(buffer, encoding))
    }

    readAsDataURL(blob) {
      this._read(blob, (buffer) => as_data_url(blob, buffer))
    }

    _read(blob, convert) {
      if (!(blob instanceof globalThis.Blob)) {
        throw new TypeError("Failed to execute 'readAsArrayBuffer' on 'FileReader': parameter 1 is not of type 'Blob'.")
      }
      if (this._readyState === LOADING) {
        throw new globalThis.DOMException('The object is in an invalid state.', 'InvalidStateError')
      }
      this._readyState = LOADING
      this._result = null
      this._error = null
      blob.arrayBuffer().then(
        (buffer) => this._finish(DONE, null, convert(buffer)),
        (error) => this._finish(DONE, error),
      )
    }

    _finish(state, error, value) {
      this._readyState = state
      this._error = error
      this._result = error === null ? (value ?? null) : null
      this.dispatchEvent(new globalThis.Event(error === null ? 'load' : 'error'))
      this.dispatchEvent(new globalThis.Event('loadend'))
    }
  }

  for (const [name, value] of [['EMPTY', EMPTY], ['LOADING', LOADING], ['DONE', DONE]]) {
    FileReader[name] = value
    FileReader.prototype[name] = value
  }

  globalThis.FileReader = FileReader
}
installFileReader(globalThis)
