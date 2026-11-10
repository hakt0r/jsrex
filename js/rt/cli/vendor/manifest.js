import { mkdir, readFile, writeFile } from '../../io.js'
import { dirname, join } from './paths.js'

const FILE = 'vendor/.jsrex/vendor.json'
const the_error = (error) => error
const as_missing = () => null

export const read_manifest = async (dir) => {
  const text = await readFile(join(dir, FILE), { encoding: 'utf8' }).catch(as_missing)
  if (text === null) return { packages: {} }
  const value = await Promise.resolve().then(() => JSON.parse(text)).catch(the_error)
  if (value instanceof Error || value === null || typeof value !== 'object') return { packages: {} }
  return { packages: value.packages ?? {} }
}

export const write_manifest = async (dir, manifest) => {
  const path = join(dir, FILE)
  await mkdir(dirname(path))
  await writeFile(path, JSON.stringify(manifest, null, 2) + '\n')
}
