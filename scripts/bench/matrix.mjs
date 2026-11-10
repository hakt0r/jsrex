// Cross-runtime protocol benchmark orchestrator.
//
// Starts one server at a time (pinned to SERVER_CORE), points the same external
// load client at every runtime, and writes scripts/bench/matrix-results.json.
// Unsupported runtime/protocol pairs are recorded instead of silently omitted.
//
//   node scripts/bench/matrix.mjs
//   PROTOCOLS="h2c ws" RUNTIMES="jsrex deno bun" node scripts/bench/matrix.mjs

import { spawn, spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { cpus, platform, release } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')

const env_list = (name, fallback) =>
  (process.env[name] ?? fallback)
    .split(/\s+/)
    .filter(Boolean)

const protocols = env_list('PROTOCOLS', 'h1 h2c h2 tls h3 ws wss')
const runtimes = env_list('RUNTIMES', 'jsrex deno bun node')
const conns_list = env_list('CONNS', '64 256 512').map(Number)
const dur = Number(process.env.DUR_MS ?? 2500)
const reps = Math.max(1, Number(process.env.REPS ?? 2))
const server_core = process.env.SERVER_CORE ?? '2'
const load_cores = process.env.LOAD_CORES ?? '3-15'
const warmup_ms = Number(process.env.WARMUP_MS ?? 250)
const out_path = process.env.OUT ?? join(here, 'matrix-results.json')
const bench_bin = process.env.BENCH_BIN ?? first_existing([join(root, 'target/release/rt-bench'), '/home/anx/.cache/jsrex-target-K/release/rt-bench'])
const jsex_bin = process.env.JSREX_CLI ?? first_existing([join(root, 'target/release/jsrex'), join(root, 'target/debug/jsrex'), '/home/anx/.cache/jsrex-target-K/release/jsrex'])

function first_existing(paths) {
  return paths.find((path) => path && existsSync(path)) ?? ''
}

const PROTOCOLS = {
  h1: { label: 'HTTP/1.1', client: 'h1', port: 18080 },
  h2c: { label: 'HTTP/2 cleartext (h2c)', client: 'curl', mode: 'h2c', port: 18081 },
  h2: { label: 'HTTP/2 over TLS', client: 'curl', mode: 'h2', port: 18443, tls: true },
  tls: { label: 'HTTPS over TLS (HTTP/1.1)', client: 'curl', mode: 'tls', port: 18443, tls: true },
  h3: { label: 'HTTP/3 over QUIC', client: 'curl', mode: 'h3', port: 18443, tls: true },
  ws: { label: 'WebSocket', client: 'ws', mode: 'ws', port: 18082 },
  wss: { label: 'WebSocket over TLS', client: 'ws', mode: 'wss', port: 18444, tls: true },
}

const SERVERS = {
  h1: { node: 'node.mjs', deno: 'deno.mjs', bun: 'bun.mjs', jsrex: 'jsrex.mjs' },
  h2c: { node: 'h2c-node.mjs', deno: 'h2c-deno.mjs', jsrex: 'h2c.mjs' },
  h2: { node: 'h2-node.mjs', deno: 'h2-deno.mjs', jsrex: 'h2.mjs' },
  tls: { node: 'tls-node.mjs', deno: 'tls-deno.mjs', bun: 'tls-bun.mjs', jsrex: 'tls-jsrex.mjs' },
  h3: { jsrex: 'quic.mjs' },
  ws: { node: 'ws-node.mjs', deno: 'ws-deno.mjs', bun: 'ws-bun.mjs', jsrex: 'ws-jsrex.mjs' },
  wss: { node: 'wss-node.mjs', deno: 'wss-deno.mjs', bun: 'wss-bun.mjs', jsrex: 'wss-jsrex.mjs' },
}

const UNSUPPORTED = {
  'h2c/bun': 'Bun.serve has no HTTP/2 server',
  'h2/bun': 'Bun.serve has no HTTP/2 server',
  'h3/deno': 'Deno has no built-in HTTP/3 server',
  'h3/bun': 'Bun has no built-in HTTP/3 server',
  'h3/node': 'Node has no built-in HTTP/3 server API',
}

const runtime_command = (runtime, file) => {
  const path = join(root, 'benches', 'compare', file)
  if (runtime === 'jsrex') return { command: jsex_bin, args: ['run', path] }
  if (runtime === 'deno') return { command: 'deno', args: ['run', '--allow-net', '--allow-env', '--allow-read', path] }
  if (runtime === 'bun') return { command: 'bun', args: [path] }
  return { command: 'node', args: [path] }
}

const run = (command, args, options = {}) =>
  spawnSync(command, args, { cwd: root, encoding: 'utf8', timeout: 120000, ...options })

const pinned = (command, args, cores) => {
  const taskset = run('taskset', ['--version'])
  if (taskset.status !== 0) return { command, args }
  return { command: 'taskset', args: ['-c', cores, command, ...args] }
}

function ensure_cert() {
  const cert = process.env.CERT ?? '/tmp/jsrex-bench-cert.pem'
  const key = process.env.KEY ?? '/tmp/jsrex-bench-key.pem'
  const ca = process.env.CA ?? '/tmp/jsrex-bench-ca.pem'
  const ca_key = process.env.CA_KEY ?? '/tmp/jsrex-bench-ca.key'
  const csr = '/tmp/jsrex-bench.csr'
  if (existsSync(cert) && existsSync(key) && existsSync(ca)) return { cert, key, ca }
  const steps = [
    ['req', '-x509', '-newkey', 'rsa:2048', '-sha256', '-nodes', '-days', '1', '-keyout', ca_key, '-out', ca, '-subj', '/CN=jsrex-bench-ca', '-addext', 'basicConstraints=critical,CA:TRUE', '-addext', 'keyUsage=critical,keyCertSign,cRLSign'],
    ['req', '-new', '-newkey', 'rsa:2048', '-sha256', '-nodes', '-keyout', key, '-out', csr, '-subj', '/CN=localhost', '-addext', 'subjectAltName=DNS:localhost,IP:127.0.0.1', '-addext', 'extendedKeyUsage=serverAuth', '-addext', 'keyUsage=critical,digitalSignature,keyEncipherment'],
    ['x509', '-req', '-in', csr, '-CA', ca, '-CAkey', ca_key, '-CAcreateserial', '-days', '1', '-sha256', '-copy_extensions', 'copy', '-out', cert],
  ]
  for (const args of steps) {
    const result = run('openssl', args)
    if (result.status !== 0) throw new Error(`openssl ${args[0]} failed: ${result.stderr}`)
  }
  rmSync(csr, { force: true })
  rmSync(`${ca}.srl`, { force: true })
  return { cert, key, ca }
}

const start_server = (runtime, protocol, identity) =>
  new Promise((resolve, reject) => {
    const config = PROTOCOLS[protocol]
    const { command, args } = runtime_command(runtime, SERVERS[protocol][runtime])
    const server_env = {
      ...process.env,
      BENCH_PORT: String(config.port),
      PORT: String(config.port),
      ...(config.tls ? { BENCH_CERT: identity.cert, BENCH_KEY: identity.key } : {}),
    }
    const launched = pinned(command, args, server_core)
    const child = spawn(launched.command, launched.args, { cwd: root, env: server_env, stdio: ['ignore', 'pipe', 'pipe'] })
    let output = ''
    let settled = false
    const ready = () => {
      if (settled) return
      settled = true
      resolve(child)
    }
    const fail = (message) => {
      if (settled) return
      settled = true
      child.kill('SIGKILL')
      reject(new Error(`${message}\n${output}`))
    }
    const collect = (chunk) => {
      output += chunk
      if (output.includes('listening:')) ready()
    }
    child.stdout.on('data', collect)
    child.stderr.on('data', collect)
    child.on('exit', (code) => {
      if (!settled) fail(`${runtime} ${protocol} exited with ${code}`)
    })
    child.on('error', (error) => fail(error.message))
    setTimeout(() => fail(`${runtime} ${protocol} did not bind in time`), 20000)
  })

const stop_server = (child) =>
  new Promise((resolve) => {
    if (!child || child.exitCode !== null) return resolve()
    child.once('exit', resolve)
    child.kill('SIGTERM')
    setTimeout(() => {
      if (child.exitCode === null) child.kill('SIGKILL')
    }, 2000)
    setTimeout(resolve, 2500)
  })

const parse = (output) => {
  const field = (name) => output.match(new RegExp(`${name}=(\\S+)`))?.[1] ?? ''
  return {
    rps: Number(field('rps') || 0),
    errors: Number(field('errors') || 0),
    p50_us: Number(field('p50_us') || 0),
    p99_us: Number(field('p99_us') || 0),
    seconds: Number(field('seconds') || 0),
    client: field('client') || field('protocol') || '',
    raw: output.trim(),
  }
}

const h1_client = (protocol, conns) => {
  const args = ['127.0.0.1', String(PROTOCOLS[protocol].port), String(conns), String(dur), String(process.env.DEPTH ?? 8)]
  const launched = pinned(bench_bin, args, load_cores)
  return run(launched.command, launched.args)
}

const curl_client = (protocol, conns, identity) => {
  const config = PROTOCOLS[protocol]
  const client_env = {
    ...process.env,
    BENCH_MODE: config.mode,
    BENCH_HOST: '127.0.0.1',
    BENCH_PORT: String(config.port),
    BENCH_PATH: '/',
    BENCH_CONNS: String(conns),
    BENCH_DUR_MS: String(dur),
    BENCH_WARMUP_MS: String(warmup_ms),
    BENCH_CERT: identity.ca,
    BENCH_SERVER_NAME: 'localhost',
  }
  const launched = pinned('bash', [join(root, 'scripts/bench/curl_client.sh')], load_cores)
  return run(launched.command, launched.args, { env: client_env })
}

const ws_client = (protocol, conns) => {
  const config = PROTOCOLS[protocol]
  const client_env = {
    ...process.env,
    BENCH_MODE: config.mode,
    BENCH_HOST: '127.0.0.1',
    BENCH_PORT: String(config.port),
    BENCH_PATH: '/',
    BENCH_CONNS: String(conns),
    BENCH_DUR_MS: String(dur),
    BENCH_WARMUP_MS: String(warmup_ms),
    BENCH_DEPTH: String(process.env.WS_DEPTH ?? 8),
    ...(config.mode === 'wss' ? { NODE_TLS_REJECT_UNAUTHORIZED: '0' } : {}),
  }
  const launched = pinned('node', [join(root, 'scripts/bench/ws_client.mjs')], load_cores)
  return run(launched.command, launched.args, { env: client_env, timeout: dur * 4 + 30000 })
}

const measure = (protocol, conns, identity) => {
  const config = PROTOCOLS[protocol]
  if (config.client === 'h1') return parse(h1_client(protocol, conns).stdout ?? '')
  if (config.client === 'curl') return parse(curl_client(protocol, conns, identity).stdout ?? '')
  return parse(ws_client(protocol, conns).stdout ?? '')
}

const best = (cells) => {
  const clean = cells.filter((cell) => cell.rps > 0 && cell.errors === 0)
  const pool = clean.length > 0 ? clean : cells.filter((cell) => cell.rps > 0)
  if (pool.length === 0) return null
  return pool.reduce((left, right) => (right.rps > left.rps ? right : left))
}

const governor = () => {
  const result = run('cat', ['/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor'])
  return result.status === 0 ? result.stdout.trim() : 'unknown'
}

const main = async () => {
  if (platform() !== 'linux') throw new Error('matrix.mjs needs Linux for taskset and io_uring')
  if (!bench_bin) throw new Error('rt-bench is not built: cargo build --release -p rt-bench')
  if (!jsex_bin) throw new Error('jsrex is not built: cargo build --release -p rt-cli')
  const identity = ensure_cert()
  const results = {
    date: new Date().toISOString().slice(0, 10),
    governor: governor(),
    machine: `${cpus()[0]?.model?.trim() ?? 'unknown'} · ${cpus().length} threads · Linux ${release()}`,
    method: `same external client per protocol · 1 server core · ${dur} ms · ${reps} reps · best of ${conns_list.join('/')} conns · 0 errors`,
    serverCore: server_core,
    loadCores: load_cores,
    protocols: {},
  }

  for (const protocol of protocols) {
    const config = PROTOCOLS[protocol]
    if (!config) throw new Error(`unknown protocol ${protocol}`)
    const protocol_result = { label: config.label, client: config.client, runtimes: {} }
    console.log(`\n=== ${protocol} — ${config.label} ===`)
    for (const runtime of runtimes) {
      const key = `${protocol}/${runtime}`
      const file = SERVERS[protocol]?.[runtime]
      if (!file) {
        protocol_result.runtimes[runtime] = { supported: false, reason: UNSUPPORTED[key] ?? 'not implemented' }
        console.log(`  ${runtime.padEnd(6)} unsupported: ${protocol_result.runtimes[runtime].reason}`)
        continue
      }
      let server
      try {
        server = await start_server(runtime, protocol, identity)
      } catch (error) {
        protocol_result.runtimes[runtime] = { supported: true, failed: true, error: String(error.message).slice(0, 4000) }
        console.log(`  ${runtime.padEnd(6)} server failed`)
        continue
      }
      await new Promise((resolve) => setTimeout(resolve, 100))
      const cells = []
      for (const conns of conns_list) {
        for (let rep = 0; rep < reps; rep++) {
          const cell = measure(protocol, conns, identity)
          cells.push({ conns, ...cell })
          console.log(`  ${runtime.padEnd(6)} conns=${String(conns).padEnd(4)} rps=${cell.rps} errors=${cell.errors}`)
        }
      }
      await stop_server(server)
      const result = best(cells)
      protocol_result.runtimes[runtime] = result
        ? { supported: true, rps: result.rps, errors: result.errors, conns: result.conns, p50_us: result.p50_us, p99_us: result.p99_us, client: result.client, cells }
        : { supported: true, failed: true, error: 'no successful load cell', cells }
    }
    results.protocols[protocol] = protocol_result
  }

  mkdirSync(dirname(out_path), { recursive: true })
  writeFileSync(out_path, JSON.stringify(results, null, 2) + '\n')
  console.log(`\nwrote ${out_path}`)
}

await main()
