// `ImageBitmap` and `createImageBitmap`, installed at boot by `engine/boot.rs`
// after `blob.js`. Decoding is native (`op_web_image_decode`, PNG/JPEG only,
// RGBA8). The spec's crop/scale window (`sx`/`sy`/`sw`/`sh`) and the
// `premultiplyAlpha`/`colorSpaceConversion` options are accepted but ignored:
// there is no canvas surface to honour them yet.
function installImageBitmap(globalThis) {
  const INTERNAL = Symbol('ImageBitmap')
  const Blob = globalThis.Blob
  const DOMException = globalThis.DOMException
  const SUPPORTED_TYPES = new Set(['image/png', 'image/jpeg'])

  const baseType = (type) => String(type ?? '').split(';')[0].trim().toLowerCase()
  const wrap = (decoded) => new ImageBitmap(INTERNAL, decoded)

  class ImageBitmap {
    constructor(token, decoded) {
      if (token !== INTERNAL) throw new TypeError('Illegal constructor')
      Object.defineProperty(this, '_decoded', { value: decoded, writable: true, enumerable: false })
      Object.defineProperty(this, '_closed', { value: false, writable: true, enumerable: false })
    }

    get width() {
      return this._closed ? 0 : this._decoded.width
    }

    get height() {
      return this._closed ? 0 : this._decoded.height
    }

    get closed() {
      return this._closed
    }

    close() {
      if (this._closed) return
      this._closed = true
      this._decoded = null
    }

    get [Symbol.toStringTag]() {
      return 'ImageBitmap'
    }
  }

  const decodeBlob = async (blob) => {
    const type = baseType(blob.type)
    if (type && !SUPPORTED_TYPES.has(type))
      throw new TypeError(`createImageBitmap: unsupported image type ${type}`)
    const bytes = new Uint8Array(await blob.arrayBuffer())
    return wrap(globalThis.core.op('op_web_image_decode', bytes))
  }

  const cloneBitmap = (source) => {
    if (source.closed) throw new DOMException('The ImageBitmap is closed', 'InvalidStateError')
    return wrap(source._decoded)
  }

  const createImageBitmap = async (source, options = {}) => {
    if (source instanceof Blob) return decodeBlob(source)
    if (source instanceof ImageBitmap) return cloneBitmap(source)
    throw new TypeError('createImageBitmap: source must be a Blob or ImageBitmap')
  }

  globalThis.ImageBitmap = ImageBitmap
  globalThis.createImageBitmap = createImageBitmap
}
installImageBitmap(globalThis)
