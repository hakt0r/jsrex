import { readFile, writeFile } from '../../io.js'
import { join } from './paths.js'

const FILE = 'importmap.json'
const the_error = (error) => error
const as_missing = () => null

export const read_import_map = async (dir) => {
  const text = await readFile(join(dir, FILE), { encoding: 'utf8' }).catch(as_missing)
  if (text === null) return { imports: {} }
  const value = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  if (value instanceof Error || value === null || typeof value !== 'object') {
    throw new Error('vendor: ' + FILE + ' is not valid JSON')
  }
  if (value.imports === null || typeof value.imports !== 'object') value.imports = {}
  return value
}

export const write_import_map = async (dir, map) => {
  await writeFile(join(dir, FILE), JSON.stringify(map, null, 2) + '\n')
}

export const set_entry = (map, key, target) => {
  map.imports[key] = target
}

export const delete_entry = (map, key) => {
  delete map.imports[key]
}
