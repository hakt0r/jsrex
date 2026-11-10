// Entry for `jsrex add rt:...`, `modules --remote` and `upgrade`: fetch the
// manifest, then list or install. `--tui` hands the install to the dashboard.

import { fetchManifest } from './modules/fetch.js'
import { installAll } from './modules/install.js'
import { select } from './modules/manifest.js'
import { run as runTui } from './modules/tui.js'

const options = globalThis.__jsrexModules
if (!options) throw new Error('modules: __jsrexModules is not set')

const base = String(options.base ?? '').replace(/\/+$/, '')
if (!base) throw new Error('modules: no download source (use --from URL or JSREX_MODULES_URL)')

const remote = await fetchManifest(base, options.buildId)
const chosen = select(remote, options.specs ?? [])

if (options.list) {
  if (options.json) console.log(JSON.stringify(chosen))
  else for (const entry of chosen) console.log(`${entry.specifier}\t${entry.file}\t${entry.sha256}`)
} else {
  if (chosen.length === 0) throw new Error('modules: no matching module in the manifest')
  const animated = options.tui
    ? await runTui({
        base,
        buildId: options.buildId,
        dir: options.dir,
        chosen,
        packages: remote.packages,
      })
    : false
  if (!animated) {
    await installAll(chosen, base, options.dir, options.buildId, remote.packages)
    console.log(`installed ${chosen.map((entry) => entry.specifier).join(', ')}`)
  }
}
