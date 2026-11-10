// X-Resource 1.2 request opcodes and client-id masks.

export const XRES = Object.freeze({
  QueryVersion: 0,
  QueryClients: 1,
  QueryClientResources: 2,
  QueryClientPixmapBytes: 3,
  QueryClientIds: 4,
  QueryResourceBytes: 5,
})

export const XRES_CLIENT_ID_MASK = Object.freeze({
  LocalClientPid: 0x01,
  LocalClientPid2: 0x02,
})

export const XRES_NAME = 'X-Resource'
export const XRES_VERSION = Object.freeze({ major: 1, minor: 2 })
