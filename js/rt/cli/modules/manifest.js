// The module manifest: parse, render and select entries.
//
// `package` lines name a specifier that stands for several modules (`rt:http`
// for the client and server halves). `rt:all` is the install-time meta
// specifier and means every module the source carries; neither has a `.so`.

import { readFile } from '../../io.js'

export const ALL = 'rt:all'

const fields = (line) => line.split(/\s+/)

export const parse = (text) => {
  const manifest = { build: '', entries: [], packages: [] }
  for (const raw of text.split('\n')) {
    const line = raw.trim()
    if (!line || line.startsWith('#')) continue
    const parts = fields(line)
    const [first, second, third] = parts
    if (first === 'build') manifest.build = second ?? ''
    else if (first === 'package') manifest.packages.push({ name: second, members: parts.slice(2) })
    else manifest.entries.push({ specifier: first, file: second, sha256: third })
  }
  return manifest
}

export const render = (manifest) => {
  const entries = manifest.entries
    .slice()
    .sort((left, right) => left.specifier.localeCompare(right.specifier))
  const packages = (manifest.packages ?? [])
    .slice()
    .sort((left, right) => left.name.localeCompare(right.name))
  const lines = ['# jsrex modules v1', `build ${manifest.build}`]
  for (const item of packages) lines.push(`package ${item.name} ${item.members.join(' ')}`)
  for (const entry of entries) lines.push(`${entry.specifier} ${entry.file} ${entry.sha256}`)
  return lines.join('\n') + '\n'
}

export const readLocal = async (path, build) => {
  const text = await readFile(path, { encoding: 'utf8' }).catch(() => '')
  const parsed = text ? parse(text) : { build, entries: [], packages: [] }
  return parsed.build === build ? parsed : { build, entries: [], packages: [] }
}

const expandOne = (manifest, spec, seen = []) => {
  if (spec === ALL) return manifest.entries.map((entry) => entry.specifier)
  if (seen.includes(spec)) throw new Error(`modules: package cycle at ${spec}`)
  const item = (manifest.packages ?? []).find((candidate) => candidate.name === spec)
  if (!item) {
    if (!manifest.entries.some((entry) => entry.specifier === spec)) {
      throw new Error(`modules: not provided: ${spec}`)
    }
    return [spec]
  }
  return item.members.flatMap((member) => expandOne(manifest, member, [...seen, spec]))
}

export const expand = (manifest, specs) => {
  if (specs.length === 0) return manifest.entries.map((entry) => entry.specifier)
  return [...new Set(specs.flatMap((spec) => expandOne(manifest, spec)))]
}

export const select = (manifest, specs) => {
  const chosen = expand(manifest, specs)
  return manifest.entries.filter((entry) => chosen.includes(entry.specifier))
}
