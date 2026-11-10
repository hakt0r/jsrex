import { configValue } from '../config.js'
import { bless, blessed, unbless } from '../service.js'

const DEFAULT_BIN = '/usr/local/bin/jsrex'

const binary_of = async (options) => options.bin ?? (await configValue(['bin'], DEFAULT_BIN))

export const run = async (options, deps = {}) => {
  const binary = await binary_of(options)
  if (options.verb === 'bless') {
    const result = await bless({ binary, capability: options.capability }, deps)
    console.log(`blessed ${result.binary} (${result.capability})`)
    return { ok: true, ...result }
  }
  if (options.verb === 'caps') {
    const yes = await blessed({ binary }, deps)
    console.log(`${binary}: ${yes ? 'blessed' : 'not blessed'}`)
    return { ok: true, binary, blessed: yes }
  }
  if (options.verb === 'unbless') {
    const result = await unbless({ binary }, deps)
    console.log(`unblessed ${result.binary}`)
    return { ok: true, ...result }
  }
  throw new Error(`jsrex dev: unknown verb ${options.verb}`)
}

const options = globalThis.__jsrexDev
if (options) await run(options)
