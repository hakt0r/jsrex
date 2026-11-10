// extensions — bind consumer handler modules to the wire metadata and majors.

import { EXTENSIONS } from './protocol/extensions.js'

/**
 * Assign majors sequentially from 128 in the order of EXTENSIONS, then verify
 * every module has a matching wire record. A missing module is a startup
 * failure, not a lazy import. Majors never move: an unadvertised extension
 * keeps its opcode out of byMajor so a request for it becomes BadRequest.
 */
export const install_extensions = (state, { modules, advertised = () => true } = {}) => {
  const by_name = new Map(modules.map((extension) => [extension.name, extension]))
  const by_major = new Map()
  const by_name_entry = new Map()
  let major = 128
  for (const wire of EXTENSIONS) {
    const extension = by_name.get(wire.name)
    if (extension === undefined) throw new Error(`x11: no handler for extension ${wire.name}`)
    const entry = {
      name: wire.name,
      major,
      version: wire.version,
      firstEvent: wire.firstEvent ?? 0,
      firstError: wire.firstError ?? 0,
      extension,
    }
    if (advertised(state, wire.name)) {
      by_major.set(major, entry)
      by_name_entry.set(wire.name, entry)
      for (const alias of extension.aliases ?? []) by_name_entry.set(alias, entry)
    }
    major += 1
  }
  state.byMajor = by_major
  state.byName = by_name_entry
  state.extensions = by_name_entry
  return state
}

export const query_extension = (state, name) => state.byName.get(name) ?? null
