// rt:net upload — push a live request body into a native outgoing request.

import { OPS, native } from './bridge.js'
import { bodyToBytes } from './body.js'

const EMPTY = new Uint8Array(0)

let nextId = 1

export const newUploadId = () => nextId++

/** The rt:net transport's upload sink. */
export const NET_UPLOAD = {
  register: (id) => native(OPS.fetchUploadRegister, id),
  push: (id, chunk, end) => native(OPS.fetchUpload, id, chunk, end),
  cancel: (id) => native(OPS.fetchUploadCancel, id),
}

export async function pumpUpload(id, stream, sink = NET_UPLOAD) {
  const reader = stream.getReader()
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    await sink.push(id, bodyToBytes(value), false)
  }
  await sink.push(id, EMPTY, true)
}

export const cancelUpload = (id, sink = NET_UPLOAD) => sink.cancel(id)
