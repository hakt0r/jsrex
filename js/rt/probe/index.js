import { debug } from './debug.js'
import { health } from './health.js'
import { status } from './status.js'

export { bridge, remote_session } from './bridge.js'
export { debug } from './debug.js'
export { incision, incise, json, not_found, text } from './envelope.js'
export { health } from './health.js'
export { status } from './status.js'

export const PROBES = { debug, health, status }

export const create = (name, options = {}) => {
  const build = PROBES[name]
  if (typeof build !== 'function') throw new TypeError(`probe: unknown probe ${name}`)
  return build(options)
}
