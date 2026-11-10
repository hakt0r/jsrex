// rt:net file handle — a Blob-like view of a path for zero-copy responses.

import { coreBridge } from './bridge.js'

const CONTENT_TYPES = new Map([
  ['html', 'text/html; charset=utf-8'],
  ['htm', 'text/html; charset=utf-8'],
  ['css', 'text/css; charset=utf-8'],
  ['js', 'text/javascript; charset=utf-8'],
  ['mjs', 'text/javascript; charset=utf-8'],
  ['json', 'application/json; charset=utf-8'],
  ['txt', 'text/plain; charset=utf-8'],
  ['log', 'text/plain; charset=utf-8'],
  ['svg', 'image/svg+xml'],
  ['png', 'image/png'],
  ['jpg', 'image/jpeg'],
  ['jpeg', 'image/jpeg'],
  ['gif', 'image/gif'],
  ['webp', 'image/webp'],
  ['ico', 'image/x-icon'],
  ['woff2', 'font/woff2'],
  ['wasm', 'application/wasm'],
])

const type_of = (path) => {
  const dot = path.lastIndexOf('.')
  return dot === -1 ? null : CONTENT_TYPES.get(path.slice(dot + 1).toLowerCase()) ?? null
}

/**
 * A File/Blob-like handle to a path, à la `Bun.file`.
 *
 * `new Response(file(path))` serves the file **zero-copy**: the bytes are
 * `mmap`'d and sent from the mapping (no copy into user space). `size`/`type`
 * come from a native `stat`.
 */
export function file(path) {
  const p = String(path)
  const core = coreBridge()
  let info = null
  if (core && typeof core.op === 'function') {
    try {
      info = core.op('op_net_file_info', p)
    } catch {
      info = null
    }
  }
  return {
    __jsrexFile: true,
    path: p,
    size: info ? info.size : null,
    type: info ? info.type ?? null : null,
  }
}
