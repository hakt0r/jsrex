// rt:compile — assemble a standalone executable from in-memory files.
//
//   import { addBlob, addFile, addDir, compile } from 'rt:compile'
//
// The built-in modules and `vendor/` are already compiled into the `jsrex`
// binary. This module only collects the application files and asks the runtime
// to append them to a copy of that binary.

const files = new Map()

const op = (name, ...args) => {
  const core = globalThis.core
  if (!core || typeof core.op !== 'function') throw new Error('rt:compile needs the jsrex runtime')
  return core.op(name, ...args)
}

const normalize = (path) => {
  const parts = String(path)
    .replace(/^\/+/, '')
    .split('/')
    .filter((part) => part !== '' && part !== '.')
  if (parts.length === 0) throw new TypeError('rt:compile: empty virtual path')
  if (parts.includes('..')) throw new TypeError(`rt:compile: path escapes the root: ${path}`)
  return parts.join('/')
}

const toBytes = async (value) => {
  if (value instanceof Uint8Array) return value
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (typeof value === 'string') return new TextEncoder().encode(value)
  if (Array.isArray(value)) return Uint8Array.from(value)
  if (typeof Blob === 'function' && value instanceof Blob) return new Uint8Array(await value.arrayBuffer())
  throw new TypeError('rt:compile: expected a Blob, File, ArrayBuffer, Uint8Array or string')
}

const entriesOf = async (folder) => {
  if (folder instanceof Map) return folder.entries()
  if (folder && typeof folder.entries === 'function') return folder.entries()
  return Object.entries(folder ?? {})
}

export const addBlob = async (virtualPath, blob) => {
  const path = normalize(virtualPath)
  files.set(path, await toBytes(blob))
  return path
}

export const addFile = async (virtualPath, file) => addBlob(virtualPath, file)

const isFolderValue = (value) =>
  value &&
  typeof value === 'object' &&
  !ArrayBuffer.isView(value) &&
  !(typeof Blob === 'function' && value instanceof Blob)

export const addDir = async (virtualPath, folder) => {
  for await (const [name, value] of await entriesOf(folder)) {
    const path = `${normalize(virtualPath)}/${name}`
    if (value && typeof value === 'object' && value.kind === 'directory') await addDir(path, value)
    else if (value && typeof value === 'object' && value.kind === 'file') await addFile(path, await value.getFile())
    else if (isFolderValue(value)) await addDir(path, value)
    else await addBlob(path, value)
  }
}

export const reset = () => {
  files.clear()
}

export const readBlob = async (virtualPath) => {
  const path = normalize(virtualPath)
  const local = files.get(path)
  if (local) return local.slice()
  const bytes = await op('op_core_asset_read', path)
  return bytes === null ? null : new Uint8Array(bytes)
}

export const readText = async (virtualPath) => {
  const bytes = await readBlob(virtualPath)
  return bytes === null ? null : new TextDecoder().decode(bytes)
}

export const compile = async ({ entry, out = '', importMap = null } = {}) => {
  const start = normalize(entry)
  if (!files.has(start)) throw new TypeError(`rt:compile: entry ${start} was not added`)

  const paths = [...files.keys()]
  const lens = paths.map((path) => files.get(path).length)
  const total = lens.reduce((sum, length) => sum + length, 0)
  const data = new Uint8Array(total)
  let offset = 0
  for (const bytes of files.values()) {
    data.set(bytes, offset)
    offset += bytes.length
  }

  const map = importMap === null ? '' : typeof importMap === 'string' ? importMap : JSON.stringify(importMap)
  return op('op_core_compile_bundle', paths, lens, start, out, map, data)
}
