// MIT-SHM 1.2 minor opcodes, completion event and segment error.

import { writer } from './writer.js'

export const MIT_SHM = Object.freeze({
  QueryVersion: 0,
  Attach: 1,
  Detach: 2,
  PutImage: 3,
  GetImage: 4,
  CreatePixmap: 5,
  AttachFd: 6,
  CreateSegment: 7,
})

export const MIT_SHM_ERROR = Object.freeze({
  BadSeg: 0,
})

export const MIT_SHM_EVENT = Object.freeze({
  Completion: 0,
})

export const MIT_SHM_NAME = 'MIT-SHM'
export const MIT_SHM_VERSION = Object.freeze({ major: 1, minor: 2 })

/**
 * The server emits one Completion event per ShmPutImage that asked for it. The
 * client uses it as the "server has consumed my segment" acknowledgement, so a
 * missing event stalls the frame loop after the first two frames.
 */
export const completion_event = (sequence, values, little = true) => {
  const { eventBase, drawable, minor = MIT_SHM.PutImage, major, shmseg, offset } = values
  const w = writer({ little, size: 32 })
  w.u8(eventBase + MIT_SHM_EVENT.Completion).u8(0).u16(sequence)
  w.u32(drawable).u16(minor).u8(major).u8(0)
  w.u32(shmseg).u32(offset)
  while (w.length < 32) w.pad(1)
  return w.finish()
}
