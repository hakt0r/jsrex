import { add, remove } from './vendor/run.js'

const options = globalThis.__jsrexVendor
if (!options) throw new Error('vendor: __jsrexVendor is not set')

if (options.mode === 'add') await add(options)
else await remove(options)
