import { mkdir, remove as remove_path, writeFile } from '../../io.js'
import { parse_spec, load_registries, registry_url } from './spec.js'
import { vendor_graph } from './fetch.js'
import { read_manifest, write_manifest } from './manifest.js'
import { read_import_map, write_import_map, set_entry, delete_entry } from './importmap.js'
import { dirname, join } from './paths.js'

const as_false = () => false

export const add = async (options) => {
  const dir = options.dir ?? '.'
  await mkdir(dir)
  const spec = parse_spec(options.spec, options.alias)
  const url = registry_url(spec, await load_registries(dir, options.registries))
  const graph = await vendor_graph({ ...spec, url })
  const manifest = await read_manifest(dir)
  const previous = manifest.packages[spec.key]
  const keep = shared_files(manifest, spec.key)
  await drop_stale(dir, previous, graph.files, keep)
  await write_files(dir, graph.files)
  const map = await read_import_map(dir)
  set_entry(map, spec.key, './' + graph.entry)
  await write_import_map(dir, map)
  manifest.packages[spec.key] = { spec: options.spec, url, entry: graph.entry, files: [...graph.files.keys()] }
  await write_manifest(dir, manifest)
  console.log('added ' + spec.key + ' → ' + graph.entry + ' (' + graph.files.size + ' files)')
}

export const remove = async (options) => {
  const dir = options.dir ?? '.'
  const manifest = await read_manifest(dir)
  const key = find_key(manifest, options.spec)
  if (key === null) throw new Error('vendor: no vendored package matches `' + options.spec + '`')
  const record = manifest.packages[key]
  const keep = shared_files(manifest, key)
  const map = await read_import_map(dir)
  delete_entry(map, key)
  await write_import_map(dir, map)
  await drop_files(dir, record.files.filter((path) => !keep.has(path)))
  delete manifest.packages[key]
  await write_manifest(dir, manifest)
  console.log('removed ' + key + ' (' + record.files.length + ' files)')
}

const drop_stale = async (dir, previous, current, keep) => {
  if (previous === undefined) return
  const live = new Set(current.keys())
  await drop_files(dir, previous.files.filter((path) => !live.has(path) && !keep.has(path)))
}

const shared_files = (manifest, key) =>
  new Set(
    Object.entries(manifest.packages)
      .filter(([other]) => other !== key)
      .flatMap(([, record]) => record.files),
  )

const write_files = async (dir, files) => {
  for (const [path, text] of files) {
    await mkdir(dirname(join(dir, path)))
    await writeFile(join(dir, path), text)
  }
}

const drop_files = async (dir, paths) => {
  for (const path of paths) await remove_path(join(dir, path)).catch(as_false)
  for (const path of prune_order(paths)) await prune_chain(dir, path)
}

const prune_order = (paths) =>
  [...new Set(paths.map(dirname))].sort((left, right) => right.split('/').length - left.split('/').length)

const prune_chain = async (dir, path) => {
  let current = path
  while (current.startsWith('vendor/')) {
    const removed = await remove_path(join(dir, current)).then(as_true).catch(as_false)
    if (!removed) return
    current = dirname(current)
  }
}

const as_true = () => true

const find_key = (manifest, spec) => {
  const keys = Object.keys(manifest.packages)
  if (keys.includes(spec)) return spec
  const stripped = spec.replace(/^[a-z][a-z0-9+.-]*:/i, '').replace(/@[^@/]*$/, '')
  return keys.find((key) => key === stripped) ?? null
}
