// core/hosts — ChangeHosts, ListHosts and SetAccessControl, the wire face of
// the access-control list. xhost speaks only these three requests.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { HOST_FAMILY, add_host, remove_host, set_access_control as apply_access_control } from '../access.js'

const INSERT = 0
const DELETE = 1

const decoder = new TextDecoder()

const decode_internet = (bytes) => {
  if (bytes.length !== 4) return null
  return `${bytes[0]}.${bytes[1]}.${bytes[2]}.${bytes[3]}`
}

const decode_local = (bytes) => {
  let end = bytes.length
  while (end > 0 && bytes[end - 1] === 0) end -= 1
  return end === 0 ? null : decoder.decode(bytes.subarray(0, end))
}

const decode_address = (family, bytes) => {
  if (family === HOST_FAMILY.Internet) return decode_internet(bytes)
  if (family === HOST_FAMILY.Local) return decode_local(bytes)
  return null
}

const encode_address = (family, address) => {
  if (family === HOST_FAMILY.Internet) return Uint8Array.from(address.split('.').map(Number))
  return new TextEncoder().encode(address)
}

const write_host = (w, host) => {
  const bytes = encode_address(host.family, host.address)
  w.u8(host.family).u8(0).u16(bytes.length).bytes(bytes).align()
}

const change_hosts = (ctx) => {
  const mode = ctx.req.data
  const r = ctx.req.r
  const family = r.u8()
  r.pad(1)
  const length = r.u16()
  const address = decode_address(family, r.take(length))
  if (address === null) return ctx.error(ERROR.Value, family)
  if (mode === INSERT) add_host(ctx.state.access, family, address)
  else if (mode === DELETE) remove_host(ctx.state.access, family, address)
  else return ctx.error(ERROR.Value, mode)
  return null
}

const list_hosts = (ctx) => {
  const access = ctx.state.access
  return ctx.reply(access.enabled ? 1 : 0, (w) => {
    w.u16(access.hosts.length).pad(22)
    for (const host of access.hosts) write_host(w, host)
  })
}

const set_access_control = (ctx) => {
  const mode = ctx.req.data
  if (mode !== 0 && mode !== 1) return ctx.error(ERROR.Value, mode)
  apply_access_control(ctx.state.access, mode === 1)
  return null
}

export const HOSTS_HANDLERS = Object.freeze({
  [CORE.ChangeHosts]: change_hosts,
  [CORE.ListHosts]: list_hosts,
  [CORE.SetAccessControl]: set_access_control,
})
