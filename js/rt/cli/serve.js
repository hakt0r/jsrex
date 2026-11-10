import { createDevServer } from '../dev.js'

const options = globalThis.__jsrexServe
if (!options) throw new Error('serve: __jsrexServe is not set')

await createDevServer(options)
