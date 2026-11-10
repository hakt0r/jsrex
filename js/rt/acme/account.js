import { chmod, mkdir, readFile, writeFile } from '../io.js'

const ALGORITHM = { name: 'ECDSA', namedCurve: 'P-256' }
const as_null = () => null

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

const cache_path = (dir, directory) => {
  const host = new URL(directory).host.replace(/[^a-z0-9.-]/gi, '_')
  return `${dir}/account-${host}.json`
}

const generate = async () => {
  const pair = await crypto.subtle.generateKey(ALGORITHM, true, ['sign', 'verify'])
  return crypto.subtle.exportKey('jwk', pair.privateKey)
}

const import_key = (jwk) => crypto.subtle.importKey('jwk', jwk, ALGORITHM, true, ['sign'])

export async function load_account(dir, directory) {
  await mkdir(dir)
  const path = cache_path(dir, directory)
  const text = await readFile(path, { encoding: 'utf8' }).catch(as_null)
  const saved = parse(text)
  const jwk = saved?.jwk ?? (await generate())
  const key = await import_key(jwk)
  return {
    key,
    jwk,
    kid: saved?.kid ?? null,
    save: (kid) => writeFile(path, JSON.stringify({ jwk, kid })).then(() => chmod(path, 0o600)),
  }
}
