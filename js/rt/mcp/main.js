import { create_server } from './server.js'
import { input } from './stdio.js'

const options = globalThis.__jsrexMcp
if (options === null || typeof options !== 'object') throw new Error('mcp: __jsrexMcp is not set')

const server = create_server(options)
for await (const line of input()) await server.receive(line)
await server.close()
