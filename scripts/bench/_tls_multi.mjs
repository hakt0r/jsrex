import { spawn } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { config_env } from './_config.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const port = String(process.env.PORT ?? 18443)
const cert = '/tmp/jsrex-ec-cert.pem'
const key = '/tmp/jsrex-ec-key.pem'
const ticket_key = '00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff'
const file = '/tmp/jsrex-probe.bin'
const bench = join(root, 'target/release/rt-bench')

const SERVERS = Number(process.env.SERVERS ?? 16)
const CLIENTS = Number(process.env.CLIENTS ?? 8)
const LG_THREADS = Number(process.env.LG_THREADS ?? 8)
const CONNS = Number(process.env.CONNS ?? 32)
const conns_override = Boolean(process.env.CONNS)
const DUR = Number(process.env.DUR_MS ?? 3000)
const REPS = Number(process.env.REPS ?? 2)
const DEPTH = Number(process.env.DEPTH ?? 1)
const only = (process.env.ONLY ?? '').split(',').filter(Boolean)

const free = () =>
  new Promise((resolve) => {
    const server = net.createServer()
    server.once('error', () => resolve(false))
    server.once('listening', () => server.close(() => resolve(true)))
    server.listen(Number(port), '127.0.0.1')
  })

const SERVER = {
  jsrex: [join(root, 'target/release/jsrex'), ['run', join(here, '_tls_server.mjs')]],
  bun: ['bun', ['run', join(here, '_bun_server.mjs')]],
  deno: ['deno', ['run', '--unstable-net', '--allow-net', '--allow-read', '--allow-env', join(here, '_deno_server.mjs')]],
  node: ['node', [join(here, '_node_server.mjs')]],
}

const ticks = (pid) => {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, 'utf8')
    const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ')
    return [Number(fields[11]), Number(fields[12])]
  } catch {
    return [0, 0]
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
    const timer = setTimeout(() => reject(new Error(`${kind} bind timeout: ${out.slice(-200)}`)), 10000)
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
      reject(new Error(`${kind} exited ${code}: ${out.slice(-300)}`))
    })
  })

const stop = async (children) => {
  await Promise.all(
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
}

const start = async (kind, env) => {
  const children = []
  try {
    for (let i = 0; i < SERVERS; i++) children.push(await launch(kind, { REUSEPORT: '1', ...env }))
    return children
  } catch (error) {
    await stop(children)
    throw error
  }
}

const benchProc = (conns, env) =>
  new Promise((resolve) => {
    const child = spawn(bench, ['127.0.0.1', port, String(conns), String(DUR), String(DEPTH)], {
      cwd: root,
      env: {
        ...process.env,
        LG_THREADS: String(LG_THREADS),
        LG_SNI: 'localhost',
        LG_WARMUP_MS: process.env.LG_WARMUP_MS ?? '1500',
        ...env,
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let out = ''
    let err = ''
    child.stdout.on('data', (chunk) => (out += chunk))
    child.stderr.on('data', (chunk) => (err += chunk))
    const kill = setTimeout(() => child.kill('SIGKILL'), DUR + 40000)
    child.on('error', (error) => {
      clearTimeout(kill)
      resolve({ rps: 0, p50: 0, p99: 0, errors: 0, ccpu: 0, start: 0, end: 0, code: null, failure: error.message, connected: '' })
    })
    child.on('exit', (code) => {
      clearTimeout(kill)
      const parse = (name) => Number(out.match(new RegExp(`${name}=([0-9.]+)`))?.[1] ?? 0)
      resolve({
        rps: parse('rps'),
        p50: parse('p50'),
        p99: parse('p99'),
        errors: parse('errors'),
        ccpu: parse('client_cpu_us'),
        start: parse('window_start_ms'),
        end: parse('window_end_ms'),
        code,
        failure: err.trim().split('\n')[0] ?? '',
        connected: out.match(/connected=([0-9]+[/][0-9]+)/)?.[1] ?? '',
      })
    })
  })

const median = (values) => {
  const sorted = values.filter((n) => n > 0).sort((a, b) => a - b)
  return sorted.length === 0 ? 0 : sorted[Math.floor(sorted.length / 2)]
}

const run = async (kind, env, workload, clientEnv) => {
  const conns = conns_override ? CONNS : (workload.conns ?? CONNS)
  const children = await start(kind, {
    MODE: workload.mode,
    SIZE: workload.size,
    FILE: file,
    ...env,
  })
  // Sample server CPU while the clients run, so each process's ticks can be
  // charged to the measured window only. The old `before`/`after` delta over the
  // whole process lifetime billed warm-up CPU to the measured requests.
  const samples = []
  const sampler = setInterval(
    () => samples.push({ at: Date.now(), ticks: children.map((child) => ticks(child.pid)) }),
    25,
  )
  const parts = await Promise.all(
    Array.from({ length: CLIENTS }, () =>
      benchProc(conns, {
        MODE: workload.mode,
        SIZE: workload.size,
        LG_PATH: workload.path,
        LG_METHOD: workload.method ?? 'GET',
        LG_BODY_SIZE: workload.body ?? '0',
        ...env,
        ...clientEnv,
      }),
    ),
  )
  clearInterval(sampler)
  const timed = parts.filter((part) => part.start > 0 && part.end > part.start)
  const window = timed.length === 0
    ? null
    : { start: Math.min(...timed.map((p) => p.start)), end: Math.max(...timed.map((p) => p.end)) }
  const at = (pid_index, when) => {
    const fallback = samples.length === 0 ? [0, 0] : samples[samples.length - 1].ticks[pid_index]
    const before = samples.filter((s) => s.at <= when)
    return (before.length > 0 ? before[before.length - 1] : samples[0] ?? { ticks: [] }).ticks[pid_index] ?? fallback
  }
  const before = window ? children.map((_, i) => at(i, window.start)) : children.map((child) => ticks(child.pid))
  const after = window ? children.map((_, i) => at(i, window.end)) : children.map((child) => ticks(child.pid))
  const user_ticks = after.reduce((n, v, i) => n + (v[0] - before[i][0]), 0)
  const sys_ticks = after.reduce((n, v, i) => n + (v[1] - before[i][1]), 0)
  const server_ticks = user_ticks + sys_ticks
  await stop(children)
  // A load generator that lost a thread (ENOMEM on a committed-up host) or
  // bailed out early produces a number that looks fine and means nothing. The
  // cell is dropped instead of reported.
  const broken = parts.find((part) => part.code !== 0 || part.rps === 0)
  if (broken) {
    const why = broken.failure || `rt-bench exited ${broken.code}`
    throw new Error(`load generator failed: ${why}`)
  }
  const sum = (k) => parts.reduce((n, part) => n + part[k], 0)
  const rps = Math.round(sum('rps'))
  const requests = (rps * DUR) / 1000
  const cpu = requests > 0 ? (server_ticks * 10_000) / requests : 0
  return {
    rps,
    mbps: Math.round((workload.bytes * rps) / 1e6),
    errors: sum('errors'),
    cpu: cpu.toFixed(0),
    ucpu: requests > 0 ? ((user_ticks * 10_000) / requests).toFixed(0) : '0',
    scpu: requests > 0 ? ((sys_ticks * 10_000) / requests).toFixed(0) : '0',
    ccpu: (sum('ccpu') / parts.length).toFixed(1),
    p50: Math.round(median(parts.map((part) => part.p50))),
    p99: Math.round(median(parts.map((part) => part.p99))),
    per: after.map((v, i) => v[0] + v[1] - before[i][0] - before[i][1]),
  }
}

const TLS = { LG_TLS: '1' }
const CLEAR = { LG_TLS: '0' }
const RUNS = [
  ['jsrex-plain', 'jsrex', { PLAIN: 'h2c' }, CLEAR],
  ['jsrex-ktls', 'jsrex', config_env({ ktls: 'eager', ticketKey: ticket_key }), TLS],
  ['jsrex-adaptive', 'jsrex', config_env({ ticketKey: ticket_key }), TLS],
  ['jsrex-rustls', 'jsrex', config_env({ ktls: 'off', ticketKey: ticket_key }), TLS],
  ['bun', 'bun', {}, TLS],
  ['deno', 'deno', {}, TLS],
  ['node', 'node', {}, TLS],
].filter(([name]) => only.length === 0 || only.some((want) => name.includes(want)))

const WORKLOADS = [
  { label: 'TLS h1 12B GET', mode: 'hello', size: '0', path: '/', bytes: 12, conns: 64 },
  { label: 'TLS h1 1MiB GET', mode: 'file', size: '0', path: '/', bytes: 1048576, conns: 32 },
  { label: 'TLS h1 64KiB POST', mode: 'echo', size: '65536', path: '/', bytes: 65536, method: 'POST', body: '65536', conns: 32 },
  { label: 'TLS h1 256KiB POST', mode: 'echo', size: '262144', path: '/', bytes: 262144, method: 'POST', body: '262144', conns: 32 },
  { label: 'TLS h1 1MiB POST', mode: 'echo', size: '1048576', path: '/', bytes: 1048576, method: 'POST', body: '1048576', conns: 16 },
  { label: 'TLS h1 8MiB POST', mode: 'echo', size: '8388608', path: '/', bytes: 8388608, method: 'POST', body: '8388608', conns: 8 },
].filter((w) => {
  const want = process.env.WORKLOAD
  if (!want || want === 'all') return true
  return want.split(',').some((part) => {
    const needle = part.trim().toLowerCase()
    return needle.length > 0 && (w.mode === needle || w.label.toLowerCase().includes(needle))
  })
})

if (!(await free())) {
  console.error(`port ${port} is in use; stop the stale server first`)
  process.exit(2)
}

const scoreboard = []

for (const workload of WORKLOADS) {
  const conns = conns_override ? CONNS : (workload.conns ?? CONNS)
  console.log(
    `\n=== ${workload.label} · ${SERVERS} server procs × ${CLIENTS} bench procs × ${LG_THREADS} threads × ${conns} conns · ${DUR} ms ===`,
  )
  const cell = {
    label: workload.label,
    mode: workload.mode,
    bytes: workload.bytes,
    conns,
    lanes: {},
  }
  for (const [name, kind, env, clientEnv] of RUNS) {
    try {
      const cells = []
      for (let i = 0; i < REPS; i++) cells.push(await run(kind, env, workload, clientEnv))
      const clean = cells.filter((cell) => cell.errors === 0)
      const best = (clean.length > 0 ? clean : cells).reduce((a, b) => (b.rps > a.rps ? b : a))
      cell.lanes[name] = {
        rps: best.rps,
        mbps: best.mbps,
        cpu_us: Number(best.cpu),
        user_us: Number(best.ucpu),
        sys_us: Number(best.scpu),
        client_us: Number(best.ccpu),
        p50_us: best.p50,
        p99_us: best.p99,
        errors: best.errors,
      }
      console.log(
        `${name.padEnd(13)} rps=${String(best.rps).padStart(7)} MB/s=${String(best.mbps).padStart(5)} ` +
          `cpu_us=${best.cpu.padStart(5)} (u=${best.ucpu} s=${best.scpu}) ccpu_us=${best.ccpu.padStart(6)} ` +
          `p50=${String(best.p50).padStart(6)}us p99=${String(best.p99).padStart(6)}us ` +
          `errors=${best.errors} server_ticks=[${best.per.join(' ')}]`,
      )
    } catch (error) {
      const why = error.message.split('\n')[0]
      cell.lanes[name] = { failed: why }
      console.log(`${name.padEnd(13)} failed: ${why}`)
    }
  }
  scoreboard.push(cell)
  writeFileSync(
    process.env.BENCH_JSON ?? join(here, 'tls-results.json'),
    `${JSON.stringify(
      {
        date: new Date().toISOString().slice(0, 10),
        machine: `${os.cpus().length} threads · ${os.hostname()}`,
        config: { servers: SERVERS, clients: CLIENTS, threads: LG_THREADS, conns, duration_ms: DUR, reps: REPS },
        cells: scoreboard,
      },
      null,
      2,
    )}\n`,
  )
}
