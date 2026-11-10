// Fetching module manifests and artifacts, with streaming progress.

import { parse } from './manifest.js'

const SHA = 'SHA-256'
const the_error = (error) => error

const hex = (buffer) =>
  [...new Uint8Array(buffer)].map((byte) => byte.toString(16).padStart(2, '0')).join('')

export const sha256 = async (bytes) => hex(await crypto.subtle.digest(SHA, bytes))

const join = (parts, total) => {
  const joined = new Uint8Array(total)
  let offset = 0
  for (const part of parts) {
    joined.set(part, offset)
    offset += part.length
  }
  return joined
}

const stream = async (url, onDelta) => {
  const response = await fetch(url).catch(the_error)
  if (response instanceof Error) throw new Error(`modules: cannot fetch ${url}: ${response.message}`)
  if (!response.ok) throw new Error(`modules: ${url} returned ${response.status}`)
  const total = Number(response.headers.get('content-length')) || 0
  if (!response.body) return { bytes: new Uint8Array(0), total: 0 }
  const parts = []
  let received = 0
  for await (const chunk of response.body) {
    const view = new Uint8Array(chunk)
    parts.push(view)
    received += view.length
    if (onDelta) onDelta(view.length, received, total)
  }
  return { bytes: join(parts, received), total: total || received }
}

export const fetchManifest = async (base, buildId) => {
  const { bytes } = await stream(`${base}/modules.manifest`)
  const manifest = parse(new TextDecoder().decode(bytes))
  if (manifest.build !== buildId)
    throw new Error(
      `modules: ${base} was built for ${manifest.build}, this runtime is ${buildId}`,
    )
  return manifest
}

export const downloadOne = async (entry, base, onDelta) => {
  const result = await stream(`${base}/${entry.file}`, onDelta)
  const actual = await sha256(result.bytes)
  if (actual !== entry.sha256)
    throw new Error(
      `modules: ${entry.file} failed its hash check (expected ${entry.sha256}, got ${actual})`,
    )
  return result
}
