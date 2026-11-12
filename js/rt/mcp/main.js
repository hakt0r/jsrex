import { exit, exec } from 'rt:os'
import { create_server } from './server.js'
import { input } from './stdio.js'

const RELOAD_DELAY_MS = 20

const options = globalThis.__jsrexMcp
if (options === null || typeof options !== 'object') throw new Error('mcp: __jsrexMcp is not set')

const attempt = (run) => {
  try {
    return run()
  } catch (error) {
    return error
  }
}

const source = input()

const reload = () => {
  source.child.kill('SIGKILL')
  setTimeout(async () => {
    await server.close()
    const failure = attempt(() => exec(options.bin, ['mcp', '--dir', options.cwd]))
    const detail = failure instanceof Error ? failure.message : 'exec returned'
    console.error('mcp: cannot relaunch ' + options.bin + ': ' + detail)
    exit(1)
  }, RELOAD_DELAY_MS)
  return 'in place'
}

const server = create_server(options, { reload })

for await (const line of source.lines) await server.receive(line)
await server.close()
