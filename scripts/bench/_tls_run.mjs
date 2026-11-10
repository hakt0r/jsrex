import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { config_env } from './_config.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const port = '18443'
const cert = '/tmp/jsrex-bench-cert.pem'
const key = '/tmp/jsrex-bench-key.pem'
const file = '/tmp/jsrex-probe.bin'
const workers = Number(process.env.WORKERS ?? 6)
const conns = Number(process.env.CONNS ?? 16)
const dur = Number(process.env.DUR_MS ?? 3000)
const reps = Number(process.env.REPS ?? 2)

const SERVER = {
  jsrex: ['taskset', ['-c', '2', join(root, 'target/release/jsrex'), 'run', join(here, '_tls_server.mjs')]],
  bun: ['taskset', ['-c', '2', 'bun', 'run', join(here, '_bun_server.mjs')]],
  deno: ['taskset', ['-c', '2', 'deno', 'run', '--allow-net', '--allow-read', '--allow-env', join(here, '_deno_server.mjs')]],
  node: ['taskset', ['-c', '2', 'node', join(here, '_node_server.mjs')]],
}

const ticks = (pid) => {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, 'utf8')
    const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ')
    return Number(fields[11]) + Number(fields[12])
  } catch {
    return 0
  }
}

const start = (kind, env) =>
  new Promise((resolve, reject) => {
    const [cmd, args] = SERVER[kind]
    const child = spawn(cmd, args, {
      cwd: root,
      env: { ...process.env, PORT: port, CERT: cert, KEY: key, ...env },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let out = ''
    const timer = setTimeout(() => reject(new Error(`${kind} bind timeout: ${out}`)), 20000)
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
      reject(new Error(`${kind} exited ${code}: ${out.slice(0, 500)}`))
    })
  })

const stop = (child) =>
  new Promise((resolve) => {
    if (!child || child.exitCode !== null) return resolve()
    child.once('exit', resolve)
    child.kill('SIGKILL')
    setTimeout(resolve, 3000)
  })

const client = (core, env) =>
  new Promise((resolve) => {
    const child = spawn('taskset', ['-c', String(core), 'node', join(here, '_tls_client.mjs')], {
      cwd: root,
      env: { ...process.env, PORT: port, CONNS: String(conns), DUR_MS: String(dur), ...env },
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
        resolve({ requests: 0, bytes: 0, errors: 1, rps: 0, mbps: 0, p50: 0, p99: 0 })
      }
    })
  })

const run = async (kind, server_env, workload) => {
  const child = await start(kind, { MODE: workload.mode, SIZE: workload.size, FILE: file, ...server_env })
  const before = ticks(child.pid)
  const parts = await Promise.all(
    Array.from({ length: workers }, (_, i) =>
      client(3 + i, { MODE: workload.mode, SIZE: workload.size }),
    ),
  )
  const after = ticks(child.pid)
  await stop(child)
  const sum = (k) => parts.reduce((n, part) => n + part[k], 0)
  const requests = sum('requests')
  const rps = Math.round(sum('rps'))
  const cpu = requests > 0 ? ((after - before) * 10 * 1000) / requests : 0
  const lat = parts.flatMap((part) => [part.p50, part.p99]).filter((n) => n > 0).sort((a, b) => a - b)
  return {
    rps,
    mbps: Math.round(Number(workload.size) * rps / 1e6) || Math.round(sum('mbps')),
    errors: sum('errors'),
    cpu: cpu.toFixed(0),
    p50: Math.round(pct(lat, 0.5)),
    p99: Math.round(pct(lat, 0.99)),
  }
}

const pct = (sorted, p) => sorted[Math.floor(sorted.length * p)] ?? 0

const RUNS = [
  ['jsrex-ktls', 'jsrex', config_env({ ktls: 'eager' })],
  ['jsrex-rustls', 'jsrex', config_env({ ktls: 'off' })],
  ['bun', 'bun', {}],
  ['deno', 'deno', {}],
  ['node', 'node', {}],
]

const WORKLOADS = [
  { label: '1MiB GET', mode: 'file', size: '0' },
  { label: '1MiB POST', mode: 'echo', size: '1048576' },
]

for (const workload of WORKLOADS) {
  console.log(`\n=== ${workload.label} · ${workers} client procs × ${conns} conns · ${dur} ms ===`)
  for (const [name, kind, env] of RUNS) {
    try {
      const cells = []
      for (let i = 0; i < reps; i++) cells.push(await run(kind, env, workload))
      const best = cells.reduce((a, b) => (b.rps > a.rps ? b : a))
      console.log(
        `${name.padEnd(13)} rps=${String(best.rps).padStart(6)} MB/s=${String(best.mbps).padStart(5)} ` +
          `cpu_us=${best.cpu.padStart(5)} p50=${String(best.p50).padStart(6)}us p99=${String(best.p99).padStart(6)}us errors=${best.errors}`,
      )
    } catch (error) {
      console.log(`${name.padEnd(13)} failed: ${error.message.split('\n')[0]}`)
    }
  }
}
