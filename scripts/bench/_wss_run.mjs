import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import net from 'node:net'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { config_env } from './_config.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const port = '18444'
const cert = '/tmp/jsrex-ec-cert.pem'
const key = '/tmp/jsrex-ec-key.pem'
const servers = Number(process.env.SERVERS ?? 16)
const workers = Number(process.env.WORKERS ?? 12)
const conns = Number(process.env.CONNS ?? 16)
const dur = Number(process.env.DUR_MS ?? 3000)
const reps = Number(process.env.REPS ?? 2)

const SERVER = {
  jsrex: [join(root, 'target/release/jsrex'), ['run', join(here, '_wss_server.mjs')]],
  bun: ['bun', ['run', join(here, '_bun_wss.mjs')]],
  deno: ['deno', ['run', '--unstable-net', '--allow-net', '--allow-read', '--allow-env', join(here, '_deno_wss.mjs')]],
}

const free = () =>
  new Promise((resolve) => {
    const server = net.createServer()
    server.once('error', () => resolve(false))
    server.once('listening', () => server.close(() => resolve(true)))
    server.listen(Number(port), '127.0.0.1')
  })

const ticks = (pid) => {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, 'utf8')
    const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ')
    return Number(fields[11]) + Number(fields[12])
  } catch {
    return 0
  }
}

const launch = (kind, env) =>
  new Promise((resolve, reject) => {
    const [cmd, args] = SERVER[kind]
    const child = spawn(cmd, args, {
      cwd: root,
      env: { ...process.env, PORT: port, CERT: cert, KEY: key, ...env },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let out = ''
    const timer = setTimeout(() => reject(new Error(`${kind} bind timeout: ${out}`)), 10000)
    const on = (chunk) => {
      out += chunk
      if (out.includes('listening:')) {
        clearTimeout(timer)
        resolve(child)
      }
    }
    child.stdout.on('data', on)
    child.stderr.on('data', on)
    child.on('exit', (code) => {
      clearTimeout(timer)
      reject(new Error(`${kind} exited ${code}: ${out.slice(0, 300)}`))
    })
  })

const start = async (kind, env) => {
  const children = []
  try {
    for (let i = 0; i < servers; i++) children.push(await launch(kind, { REUSEPORT: '1', ...env }))
    return children
  } catch (error) {
    await stop(children)
    throw error
  }
}

const stop = (children) =>
  Promise.all(
    children.map(
      (child) =>
        new Promise((resolve) => {
          if (!child || child.exitCode !== null) return resolve()
          child.once('exit', resolve)
          child.kill('SIGKILL')
          setTimeout(resolve, 3000)
        }),
    ),
  )

const client = (size) =>
  new Promise((resolve) => {
    const child = spawn('node', [join(here, '_wss_client.mjs')], {
      cwd: root,
      env: { ...process.env, PORT: port, CONNS: String(conns), DUR_MS: String(dur), SIZE: String(size) },
      stdio: ['ignore', 'pipe', 'ignore'],
    })
    let out = ''
    child.stdout.on('data', (chunk) => (out += chunk))
    const kill = setTimeout(() => child.kill('SIGKILL'), dur + 10000)
    child.on('exit', () => {
      clearTimeout(kill)
      try {
        resolve(JSON.parse(out.trim().split('\n').at(-1)))
      } catch {
        resolve({ messages: 0, bytes: 0, errors: 1, rps: 0, mbps: 0, p50: 0, p99: 0 })
      }
    })
  })

const pct = (sorted, p) => sorted[Math.floor(sorted.length * p)] ?? 0

const run = async (kind, env, size) => {
  const children = await start(kind, env)
  const before = children.reduce((n, child) => n + ticks(child.pid), 0)
  const parts = await Promise.all(Array.from({ length: workers }, () => client(size)))
  const after = children.reduce((n, child) => n + ticks(child.pid), 0)
  await stop(children)
  const sum = (k) => parts.reduce((n, part) => n + part[k], 0)
  const messages = sum('messages')
  const rps = Math.round(sum('rps'))
  const cpu = messages > 0 ? ((after - before) * 10 * 1000) / messages : 0
  const lat = parts.flatMap((part) => [part.p50, part.p99]).filter((n) => n > 0).sort((a, b) => a - b)
  return {
    rps,
    mbps: Math.round((size * rps) / 1e6),
    errors: sum('errors'),
    cpu: cpu.toFixed(1),
    p50: Math.round(pct(lat, 0.5)),
    p99: Math.round(pct(lat, 0.99)),
  }
}

const RUNS = [
  ['jsrex-ktls', 'jsrex', config_env({ ktls: 'eager' })],
  ['jsrex-rustls', 'jsrex', config_env({ ktls: 'off' })],
  ['bun', 'bun', {}],
  ['deno', 'deno', {}],
]

if (!(await free())) {
  console.error(`port ${port} is in use; stop the stale server first`)
  process.exit(1)
}

for (const size of [64, 4096]) {
  console.log(`\n=== WSS echo ${size}B · ${servers} server procs × ${workers} clients × ${conns} conns · ${dur} ms ===`)
  for (const [name, kind, env] of RUNS) {
    try {
      const cells = []
      for (let i = 0; i < reps; i++) cells.push(await run(kind, env, size))
      const best = cells.reduce((a, b) => (b.rps > a.rps ? b : a))
      console.log(
        `${name.padEnd(13)} msg/s=${String(best.rps).padStart(8)} MB/s=${String(best.mbps).padStart(5)} ` +
          `cpu_us=${best.cpu.padStart(6)} p50=${String(best.p50).padStart(5)}us p99=${String(best.p99).padStart(6)}us errors=${best.errors}`,
      )
    } catch (error) {
      console.log(`${name.padEnd(13)} failed: ${error.message.split('\n')[0]}`)
      process.exit(1)
    }
  }
}
