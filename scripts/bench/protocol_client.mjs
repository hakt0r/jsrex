// Load client for the HTTP/2 (h2c, h2 over TLS) and HTTP/3 benchmark modes.
//
//   BENCH_MODE=h2c BENCH_PORT=18081 BENCH_CONNS=64 BENCH_DUR_MS=2000 \
//     jsrex run scripts/bench/protocol_client.mjs
//
// The in-house h2 client reuses a persistent connection per worker: the session
// pool is keyed by (scheme, host, port, alpn), so each worker's request loop is
// a sustained keep-alive loop with one in-flight stream. `BENCH_CONNS` is
// simultaneous connections, not HTTP/2 streams; the client does not yet
// interleave streams on one connection. The h3 client still handshakes per
// request.

import { fetch, readFile, env } from 'rt:std'
import { quicFetch } from 'rt:quic'

const BODY = 'hello world\n'
const MAX_SAMPLES = 200_000

const config = () => ({
  mode: env('BENCH_MODE') ?? 'h2c',
  host: env('BENCH_HOST') ?? '127.0.0.1',
  port: Number(env('BENCH_PORT') ?? 18081),
  path: env('BENCH_PATH') ?? '/',
  conns: Math.max(1, Number(env('BENCH_CONNS') ?? 64)),
  duration: Math.max(1, Number(env('BENCH_DUR_MS') ?? 2000)),
  warmup: Math.max(0, Number(env('BENCH_WARMUP_MS') ?? 0)),
  requestTimeout: Math.max(1, Number(env('BENCH_REQUEST_TIMEOUT_MS') ?? 3000)),
  cert: env('BENCH_CERT') ?? '',
  serverName: env('BENCH_SERVER_NAME') ?? 'localhost',
})

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const load_ca = async (cert) => (cert ? readFile(cert, { encoding: 'utf8' }) : undefined)

const request_h2c = (cfg) =>
  fetch(`http://${cfg.host}:${cfg.port}${cfg.path}`, {
    h2c: true,
    signal: AbortSignal.timeout(cfg.requestTimeout),
  })

const request_h2 = async (cfg, caPem) =>
  fetch(`https://${cfg.serverName}:${cfg.port}${cfg.path}`, {
    caCert: caPem,
    address: `${cfg.host}:${cfg.port}`,
    serverName: cfg.serverName,
    signal: AbortSignal.timeout(cfg.requestTimeout),
  })

const request_h3 = async (cfg, caPem) =>
  quicFetch(`https://${cfg.serverName}:${cfg.port}${cfg.path}`, {
    address: cfg.host,
    serverName: cfg.serverName,
    caPem,
    timeoutMs: cfg.requestTimeout,
  })

const response_body = async (response) =>
  response.body instanceof Uint8Array ? new TextDecoder().decode(response.body) : response.text()

const make_request = (cfg, caPem) => {
  if (cfg.mode === 'h2c') return () => request_h2c(cfg)
  if (cfg.mode === 'h2') return () => request_h2(cfg, caPem)
  if (cfg.mode === 'h3') return () => request_h3(cfg, caPem)
  throw new Error(`unknown BENCH_MODE ${JSON.stringify(cfg.mode)} (want h2c, h2 or h3)`)
}

const one_request = async (request) => {
  const started = performance.now()
  const response = await request()
  const body = await response_body(response)
  const elapsed = performance.now() - started
  if (response.status !== 200 || body !== BODY) {
    throw new Error(`bad response: status=${response.status} body=${JSON.stringify(body)}`)
  }
  return elapsed
}

const worker = async (request, end, stats) => {
  while (performance.now() < end) {
    const outcome = await one_request(request).catch((error) => error)
    if (outcome instanceof Error) {
      stats.errors += 1
      stats.first_error ??= outcome.message
      continue
    }
    stats.requests += 1
    if (stats.samples.length < MAX_SAMPLES) stats.samples.push(outcome)
  }
}

const measure = async (cfg, request, duration) => {
  const stats = { requests: 0, errors: 0, samples: [], first_error: '' }
  const started = performance.now()
  const end = started + duration
  await Promise.all(Array.from({ length: cfg.conns }, () => worker(request, end, stats)))
  return { ...stats, seconds: (performance.now() - started) / 1000 }
}

const percentile = (sorted, p) => {
  if (sorted.length === 0) return 0
  return sorted[Math.min(sorted.length - 1, Math.ceil(p * sorted.length) - 1)]
}

const report = (cfg, result) => {
  const sorted = result.samples.sort((a, b) => a - b)
  const rps = Math.round(result.requests / result.seconds)
  const p50 = Math.round(percentile(sorted, 0.5) * 1000)
  const p99 = Math.round(percentile(sorted, 0.99) * 1000)
  console.log(
    `protocol=${cfg.mode} requests=${result.requests} seconds=${result.seconds.toFixed(3)} ` +
      `rps=${rps} errors=${result.errors} p50_us=${p50} p99_us=${p99} ` +
      `concurrency=${cfg.conns} samples=${sorted.length} connection=${cfg.mode === 'h3' ? 'per-request' : 'persistent'}` +
      (result.errors > 0 ? ` first_error=${JSON.stringify(result.first_error || 'unknown')}` : ''),
  )
}

const cfg = config()
const caPem = await load_ca(cfg.cert)
const request = make_request(cfg, caPem)

if (cfg.warmup > 0) {
  await measure(cfg, request, cfg.warmup)
  await sleep(50)
}

report(cfg, await measure(cfg, request, cfg.duration))
