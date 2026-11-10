const MAGIC = Uint8Array.from([0x4a, 0x53, 0x52, 0x58, 0x31, 0x0a])
const MAGIC_LENGTH = MAGIC.length
const HEADER_OFFSET = MAGIC_LENGTH + 4
/// A compiled program carries the runtime it was built with, so a legitimate
/// bundle is tens of megabytes (dominux is 82 MB) — the cap is a sanity bound,
/// not a size policy. Nodes that want tighter limits pass `maxBytes`.
export const DEFAULT_MAX_BYTES = 512 * 1024 * 1024
const DEFAULT_MAX_FILES = 4096
const ENCODER = new TextEncoder()
const DECODER = new TextDecoder('utf-8', { fatal: true })

const the_error = (error) => error

export class BundleError extends Error {
  constructor(message) {
    super(message)
    this.name = 'BundleError'
  }
}

export async function packBundle({ host, entry, files }) {
  const parts = files.map((file) => asBytes(file.bytes))
  const body = concat(parts)
  const version = await sha256Hex(body)
  const header = encodeHeader(host, entry, version, files, parts)
  return assemble(header, body)
}

export async function parseBundle(bytes, { maxBytes = DEFAULT_MAX_BYTES, maxFiles = DEFAULT_MAX_FILES } = {}) {
  const data = asBytes(bytes)
  const header = await readSections(data, maxBytes, maxFiles)
  const files = sliceFiles(data, header.start, header.files)
  const version = await sha256Hex(concat(files.map((file) => file.bytes)))
  assertBundle(version === header.version, 'version mismatch')
  return { host: header.host, entry: header.entry, version, files }
}

const readSections = async (data, maxBytes, maxFiles) => {
  assertBundle(data.length <= maxBytes, 'bundle exceeds maxBytes')
  assertBundle(data.length >= HEADER_OFFSET, 'bundle too short')
  assertBundle(hasMagic(data), 'bad magic')
  const start = HEADER_OFFSET + readU32(data, MAGIC_LENGTH)
  assertBundle(start <= data.length, 'bad header length')
  return parseHeader(data.subarray(HEADER_OFFSET, start), start, maxFiles)
}

const parseHeader = async (bytes, start, maxFiles) => {
  const header = await decodeHeader(bytes).catch(the_error)
  assertBundle(!(header instanceof Error), 'bad header json')
  const meta = validateHeader(header, maxFiles)
  return { ...meta, start }
}

const decodeHeader = async (bytes) => JSON.parse(DECODER.decode(bytes))

const validateHeader = (header, maxFiles) => {
  assertBundle(isRecord(header), 'header must be an object')
  assertBundle(isNonEmptyString(header.host), 'host is required')
  assertBundle(isNonEmptyString(header.entry), 'entry is required')
  assertBundle(isNonEmptyString(header.version), 'version is required')
  assertBundle(Array.isArray(header.files), 'files must be an array')
  assertBundle(header.files.length <= maxFiles, 'too many files')
  return {
    host: header.host,
    entry: header.entry,
    version: header.version,
    files: validateFiles(header.files),
  }
}

const validateFiles = (files) => {
  const seen = new Set()
  return files.map((file) => validateFile(file, seen))
}

const validateFile = (file, seen) => {
  assertBundle(isRecord(file), 'file entry must be an object')
  assertBundle(isSafePath(file.path), 'unsafe file path')
  assertBundle(!seen.has(file.path), 'duplicate file path')
  assertBundle(Number.isInteger(file.size) && file.size >= 0, 'invalid file size')
  seen.add(file.path)
  return { path: file.path, size: file.size }
}

const sliceFiles = (data, offset, files) => {
  let cursor = offset
  const slices = files.map((file) => {
    const end = cursor + file.size
    assertBundle(end <= data.length, 'file data out of bounds')
    const bytes = data.subarray(cursor, end)
    cursor = end
    return { path: file.path, bytes }
  })
  assertBundle(cursor === data.length, 'trailing bytes')
  return slices
}

const encodeHeader = (host, entry, version, files, parts) => {
  const entries = files.map((file, index) => ({ path: file.path, size: parts[index].length }))
  return ENCODER.encode(JSON.stringify({ host, entry, version, files: entries }))
}

const assemble = (header, body) => {
  const bundle = new Uint8Array(HEADER_OFFSET + header.length + body.length)
  bundle.set(MAGIC, 0)
  new DataView(bundle.buffer).setUint32(MAGIC_LENGTH, header.length, true)
  bundle.set(header, HEADER_OFFSET)
  bundle.set(body, HEADER_OFFSET + header.length)
  return bundle
}

const concat = (parts) => {
  const total = parts.reduce((sum, part) => sum + part.length, 0)
  const bytes = new Uint8Array(total)
  let offset = 0
  for (const part of parts) {
    bytes.set(part, offset)
    offset += part.length
  }
  return bytes
}

const sha256Hex = async (bytes) => {
  const digest = await globalThis.crypto.subtle.digest('SHA-256', bytes)
  return toHex(new Uint8Array(digest))
}

const toHex = (bytes) => {
  let hex = ''
  for (const byte of bytes) hex += byte.toString(16).padStart(2, '0')
  return hex
}

const readU32 = (bytes, offset) =>
  new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(offset, true)

const hasMagic = (bytes) => MAGIC.every((byte, index) => bytes[index] === byte)

const asBytes = (value) => (value instanceof Uint8Array ? value : new Uint8Array(value))

const isRecord = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)

const isNonEmptyString = (value) => typeof value === 'string' && value.length > 0

const isSafePath = (path) =>
  typeof path === 'string' &&
  path.length > 0 &&
  !path.startsWith('/') &&
  !path.includes('\\') &&
  !path.includes('\0') &&
  path.split('/').every((segment) => segment !== '' && segment !== '.' && segment !== '..')

const assertBundle = (condition, message) => {
  if (!condition) throw new BundleError(message)
}
