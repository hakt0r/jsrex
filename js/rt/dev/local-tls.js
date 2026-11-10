import { op } from './op.js'
import { defaultTlsDir } from './paths.js'

const LOCAL_CERT = 'op_core_dev_local_cert'
const LOOPBACK = ['localhost', '127.0.0.1', '::1']

const as_name = (value) => String(value ?? '').trim()

const names_of = (options) => {
  const names = [...LOOPBACK, ...(options.names ?? []), options.host ?? '']
  return [...new Set(names.map(as_name).filter((name) => name !== '' && name !== '0.0.0.0' && name !== '::'))]
}

const issued = (result, names, dir) => ({
  tls: { cert: result.cert, key: result.key },
  cert: result.cert,
  key: result.key,
  ca: result.ca,
  caPath: result.caPath,
  certPath: result.certPath,
  keyPath: result.keyPath,
  dir,
  reissued: result.reissued === true,
  names,
})

export async function localCertificate(options = {}) {
  const names = names_of(options)
  const dir = options.dir ?? defaultTlsDir()
  const result = await op(LOCAL_CERT, dir, names, options.force === true)
  return issued(result, names, dir)
}
