// Installing artifacts: atomic writes and the local manifest.

import { mkdir, rename, writeFile } from '../../io.js'
import { downloadOne } from './fetch.js'
import { readLocal, render } from './manifest.js'

const noop = () => {}

const temporary = (dir, file) => `${dir}/.${file}.new`

const has = (entries, spec) => entries.some((entry) => entry.specifier === spec)

const presentPackages = (entries, local, remote) => {
  const byName = new Map(local.map((item) => [item.name, item]))
  for (const item of remote) byName.set(item.name, item)
  return [...byName.values()].filter((item) => item.members.every((member) => has(entries, member)))
}

export const prepare = (dir) => mkdir(dir).catch(noop)

export const saveModule = async (dir, entry, bytes) => {
  const staging = temporary(dir, entry.file)
  await writeFile(staging, bytes)
  await rename(staging, `${dir}/${entry.file}`)
}

export const saveManifest = async (dir, buildId, chosen, packages = []) => {
  const local = await readLocal(`${dir}/modules.manifest`, buildId)
  for (const entry of chosen) {
    const index = local.entries.findIndex((item) => item.specifier === entry.specifier)
    if (index >= 0) local.entries[index] = entry
    else local.entries.push(entry)
  }
  local.packages = presentPackages(local.entries, local.packages, packages)
  await writeFile(`${dir}/modules.manifest.new`, render(local))
  await rename(`${dir}/modules.manifest.new`, `${dir}/modules.manifest`)
}

export const installAll = async (chosen, base, dir, buildId, packages) => {
  await prepare(dir)
  const staged = await Promise.all(
    chosen.map(async (entry) => ({ entry, bytes: (await downloadOne(entry, base)).bytes })),
  )
  for (const { entry, bytes } of staged) await saveModule(dir, entry, bytes)
  await saveManifest(
    dir,
    buildId,
    staged.map((item) => item.entry),
    packages,
  )
}
