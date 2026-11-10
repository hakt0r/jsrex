// access — the host access-control list behind `xhost`. Pure state and policy;
// the wire shape lives in core/hosts.js.

export const HOST_FAMILY = Object.freeze({
  Internet: 0,
  DECnet: 1,
  Chaos: 2,
  ServerInterpreted: 5,
  Internet6: 6,
  Local: 256,
})

const LOOPBACK_V4 = /^127\./
const MAPPED_V4 = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i
const LOCAL = HOST_FAMILY.Local

export const create_access = () => ({ enabled: true, hosts: [] })

const canonical = (family, address) => (family === LOCAL ? String(address).toLowerCase() : String(address))

const loopback_address = (address) => {
  if (address === '::1') return true
  if (LOOPBACK_V4.test(address)) return true
  const mapped = MAPPED_V4.exec(address)
  return mapped !== null && LOOPBACK_V4.test(mapped[1])
}

/**
 * Unix-domain clients are local by construction, mirroring Xorg. A TCP client
 * is allowed when access control is off, when it arrives over loopback, or when
 * its numeric address was inserted with `xhost +HOST`.
 */
export const peer_allowed = (access, transport, address) => {
  if (transport === 'unix') return true
  if (access === undefined || access === null) return true
  if (access.enabled !== true) return true
  if (loopback_address(address)) return true
  const wanted = canonical(HOST_FAMILY.Internet, address)
  return access.hosts.some((host) => canonical(host.family, host.address) === wanted)
}

const index_of = (access, family, address) =>
  access.hosts.findIndex(
    (host) => host.family === family && canonical(family, host.address) === canonical(family, address),
  )

export const add_host = (access, family, address) => {
  if (index_of(access, family, address) >= 0) return false
  access.hosts.push({ family, address: canonical(family, address) })
  return true
}

export const remove_host = (access, family, address) => {
  const index = index_of(access, family, address)
  if (index < 0) return false
  access.hosts.splice(index, 1)
  return true
}

export const set_access_control = (access, enabled) => {
  access.enabled = enabled === true
}
