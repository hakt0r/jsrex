// DRI3 1.4 minor opcodes. DRI3 allocates no errors and no events.

export const DRI3 = Object.freeze({
  QueryVersion: 0,
  Open: 1,
  PixmapFromBuffer: 2,
  BufferFromPixmap: 3,
  FenceFromFD: 4,
  FDFromFence: 5,
  GetSupportedModifiers: 6,
  PixmapFromBuffers: 7,
  BuffersFromPixmap: 8,
  SetDRMDeviceInUse: 9,
  ImportSyncobj: 10,
  FreeSyncobj: 11,
})

export const DRI3_EVENT = Object.freeze({
  PresentCompleteNotify: 0,
})

export const DRI3_CAPABILITY = Object.freeze({
  None: 0,
  Syncobj: 1,
})
