import { Command, appSection, readFile, remove } from 'rt:std'
import { loadReplicas } from './replicas.js'

const CONFIG = await appSection('dns')
const CONTROL_CONFIG = CONFIG.control ?? {}

const DNSREX = '/usr/local/bin/dnsrex'
const CONTROL = '127.0.0.1:8053'
const TOKEN_FILE = '/etc/dnsrex/control.token'
const REPLICAS = '/etc/jsrex/replicas.json'
const TEMP = '/tmp/.jsrex-segment'
const INTERVAL = 1000
const TIMEOUT = 5000

const the_error = (error) => error
const as_empty = () => ''
const noop = () => {}

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

const resolve = (options) => ({
  bin: options.bin ?? CONTROL_CONFIG.bin ?? DNSREX,
  control: options.control ?? CONTROL_CONFIG.server ?? CONTROL,
  tokenFile: options.tokenFile ?? CONTROL_CONFIG.tokenFile ?? TOKEN_FILE,
  replicas: options.replicas ?? CONFIG.replicasFile ?? REPLICAS,
  interval: options.interval ?? INTERVAL,
  timeout: options.timeout ?? CONTROL_CONFIG.timeout ?? TIMEOUT,
  temp: options.temp ?? TEMP,
})

export function startReplication(options = {}) {
  const settings = resolve(options)
  let running = false
  const tick = async () => {
    if (running) return
    running = true
    const replicas = await loadReplicas(settings.replicas)
    for (const replica of replicas) await sync(replica, settings).catch(the_error)
    running = false
  }
  setInterval(tick, settings.interval)
  tick().catch(the_error)
  return { tick }
}

async function sync(replica, settings) {
  const status = await fetch(replica.url + '/_dns/status', {
    headers: { 'x-dns-sync': replica.token },
    signal: AbortSignal.timeout(settings.timeout),
  })
    .then((response) => response.json())
    .catch(the_error)
  if (status instanceof Error || status.ok !== true) return
  const out = `${settings.temp}-${replica.name ?? 'replica'}`
  const exported = await exportSegment(settings, status.seq, out)
  if (exported === null || exported.seq <= status.seq) {
    await remove(out).catch(noop)
    return
  }
  const bytes = await readFile(out).catch(the_error)
  await remove(out).catch(noop)
  if (bytes instanceof Error) return
  await postSegment(replica, bytes, exported.snapshot, settings).catch(the_error)
}

async function exportSegment(settings, from, out) {
  const child = await Promise.resolve()
    .then(() =>
      new Command(settings.bin, {
        args: [
          'export',
          '--server', settings.control,
          '--token-file', settings.tokenFile,
          '--from', String(from),
          '--out', out,
          '--json',
        ],
        stdin: 'null',
        stdout: 'piped',
        stderr: 'piped',
        signal: AbortSignal.timeout(settings.timeout),
      }).spawn(),
    )
    .catch(the_error)
  if (child instanceof Error) return null
  const [text] = await Promise.all([
    child.stdout.text().catch(as_empty),
    child.stderr.text().catch(as_empty),
    child.status.catch(the_error),
  ])
  const value = parse(text)
  return value?.ok === true ? value : null
}

function postSegment(replica, bytes, snapshot, settings) {
  return fetch(replica.url + '/_dns/segment', {
    method: 'POST',
    headers: {
      'x-dns-sync': replica.token,
      'x-dns-snapshot': snapshot ? '1' : '0',
      'content-type': 'application/octet-stream',
    },
    body: bytes,
    signal: AbortSignal.timeout(settings.timeout),
  })
}
