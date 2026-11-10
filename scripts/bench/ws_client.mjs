// WebSocket load client used by scripts/bench/matrix.mjs.
//
// One external client for every runtime: each connection keeps BENCH_DEPTH
// messages in flight, counts complete echoes, and records the send-to-receive
// time as the per-message latency sample. For `wss` the caller sets
// NODE_TLS_REJECT_UNAUTHORIZED=0 because the benchmark CA is private.

const cfg = {
  mode: process.env.BENCH_MODE ?? 'ws',
  host: process.env.BENCH_HOST ?? '127.0.0.1',
  port: Number(process.env.BENCH_PORT ?? 18082),
  path: process.env.BENCH_PATH ?? '/',
  conns: Math.max(1, Number(process.env.BENCH_CONNS ?? 64)),
  duration: Math.max(1, Number(process.env.BENCH_DUR_MS ?? 2000)),
  warmup: Math.max(0, Number(process.env.BENCH_WARMUP_MS ?? 0)),
  depth: Math.max(1, Number(process.env.BENCH_DEPTH ?? 8)),
  payload: 'x'.repeat(Math.max(1, Number(process.env.BENCH_PAYLOAD ?? 32))),
}

const MAX_SAMPLES = 200000
const scheme = cfg.mode === 'wss' ? 'wss' : 'ws'
const url = `${scheme}://${cfg.host}:${cfg.port}${cfg.path}`

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const percentile = (sorted, p) => {
  if (sorted.length === 0) return 0
  return sorted[Math.min(sorted.length - 1, Math.ceil(p * sorted.length) - 1)]
}

const measure = async (duration) => {
  const stats = { requests: 0, errors: 0, samples: [], firstError: '' }
  const sockets = []
  const started = performance.now()
  const end = started + duration

  const worker = () =>
    new Promise((resolve) => {
      const socket = new WebSocket(url)
      const pending = []
      let finished = false
      const sendOne = () => {
        if (performance.now() >= end) return
        pending.push(performance.now())
        socket.send(cfg.payload)
      }
      const finish = () => {
        if (finished) return
        finished = true
        resolve()
      }
      socket.binaryType = 'arraybuffer'
      socket.addEventListener('open', () => {
        for (let i = 0; i < cfg.depth; i++) sendOne()
      })
      socket.addEventListener('message', (event) => {
        stats.requests += 1
        if (pending.length > 0) {
          const elapsed = performance.now() - pending.shift()
          if (stats.samples.length < MAX_SAMPLES) stats.samples.push(elapsed)
        }
        if (event.data.length !== cfg.payload.length) {
          stats.errors += 1
          stats.firstError ||= 'echoed payload length mismatch'
        }
        if (performance.now() < end) sendOne()
      })
      socket.addEventListener('error', () => {
        if (performance.now() >= end) return finish()
        stats.errors += 1
        stats.firstError ||= 'socket error'
        finish()
      })
      socket.addEventListener('close', finish)
      sockets.push(socket)
    })

  const workers = Array.from({ length: cfg.conns }, worker)
  await sleep(duration)
  const seconds = (performance.now() - started) / 1000
  for (const socket of sockets) {
    try {
      socket.close()
    } catch {
      stats.errors += 1
    }
  }
  await sleep(50)
  await Promise.allSettled(workers)
  return { ...stats, seconds }
}

const report = (result) => {
  const sorted = result.samples.sort((a, b) => a - b)
  const rps = Math.round(result.requests / result.seconds)
  const p50 = Math.round(percentile(sorted, 0.5) * 1000)
  const p99 = Math.round(percentile(sorted, 0.99) * 1000)
  console.log(
    `protocol=${cfg.mode} requests=${result.requests} seconds=${result.seconds.toFixed(3)} ` +
      `rps=${rps} errors=${result.errors} p50_us=${p50} p99_us=${p99} ` +
      `concurrency=${cfg.conns} depth=${cfg.depth} samples=${sorted.length} client=node` +
      (result.errors > 0 ? ` first_error=${JSON.stringify(result.firstError || 'unknown')}` : ''),
  )
}

if (cfg.warmup > 0) await measure(cfg.warmup)
report(await measure(cfg.duration))
