// Render the HTTPS/h1 scoreboard from a _tls_multi.mjs run.
//
//   node scripts/bench/tls-graph.mjs [results.json]
//
// The harness writes scripts/bench/tls-results.json by default (BENCH_JSON
// overrides). Every metric is drawn per cell, scaled within the cell, with the
// absolute value printed at the end of each bar.

import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const source = process.argv[2] ?? join(here, 'tls-results.json')
const data = JSON.parse(readFileSync(source, 'utf8'))

const LANES = [
  { key: 'jsrex', names: ['jsrex-adaptive', 'jsrex-ktls', 'jsrex'], label: 'jsrex', color: '#ff7a3d' },
  { key: 'bun', names: ['bun'], label: 'Bun', color: '#a78bfa' },
  { key: 'deno', names: ['deno'], label: 'Deno', color: '#e5e7eb' },
  { key: 'node', names: ['node'], label: 'Node', color: '#7c8798' },
]
const PEERS = ['bun', 'deno']
const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace'

const compact = (value) => {
  if (!Number.isFinite(value) || value <= 0) return '—'
  if (value >= 1e6) return `${(value / 1e6).toFixed(2)}M`
  if (value >= 1e3) return `${(value / 1e3).toFixed(value >= 1e4 ? 0 : 1)}k`
  return String(Math.round(value))
}
const micros = (value) => (value >= 1000 ? `${(value / 1000).toFixed(1)} ms` : `${Math.round(value)} µs`)
const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
const cell_name = (cell) => cell.label.replace(/^TLS h1 /, '')

const lane_of = (cell, lane) => {
  for (const name of lane.names) {
    const result = cell.lanes[name]
    if (result && Number.isFinite(result.rps) && result.rps > 0) return { ...result, name }
  }
  return null
}

const pick = (cell, key) => {
  const lane = LANES.find((entry) => entry.key === key)
  return lane_of(cell, lane)
}

const peer_best = (cell, metric, better) => {
  const candidates = PEERS.map((key) => {
    const lane = LANES.find((entry) => entry.key === key)
    const result = lane_of(cell, lane)
    return result ? { key, lane, result } : null
  }).filter(Boolean)
  if (candidates.length === 0) return null
  return candidates.reduce((best, next) =>
    better === 'lower'
      ? next.result[metric] < best.result[metric] ? next : best
      : next.result[metric] > best.result[metric] ? next : best,
  )
}

const header = (title, subtitle, height) => `
  <rect width="100%" height="100%" fill="#0b0d10"/>
  <rect x="1" y="1" width="998" height="${height - 2}" fill="#0f1319" stroke="#1d232c" rx="16"/>
  <text x="36" y="56" fill="#f3f5f8" font-family="${FONT}" font-size="27" font-weight="700">${escape(title)}</text>
  <text x="36" y="83" fill="#8b95a5" font-family="${FONT}" font-size="14">${escape(subtitle)}</text>`

const footer = (text, y) => `
  <text x="36" y="${y}" fill="#697383" font-family="${FONT}" font-size="12">${escape(text)}</text>`

const metric_svg = ({ metric, title, subtitle, format, better }) => {
  const left = 232
  const width = 664
  const top = 122
  const row_height = 168
  const bar_height = 20
  const bar_gap = 9
  const height = top + data.cells.length * row_height + 62
  const body = data.cells
    .map((cell, index) => {
      const y = top + index * row_height
      const values = LANES.map((lane) => ({ lane, result: lane_of(cell, lane) }))
      const usable = values.filter(({ result }) => result)
      const max = Math.max(1, ...usable.map(({ result }) => result[metric]))
      const best = usable.reduce(
        (winner, entry) =>
          !winner || (better === 'lower' ? entry.result[metric] < winner.result[metric] : entry.result[metric] > winner.result[metric])
            ? entry
            : winner,
        null,
      )
      const bars = values
        .map(({ lane, result }, slot) => {
          const bar_y = y + 40 + slot * (bar_height + bar_gap)
          if (!result) {
            return `<text x="${left - 14}" y="${bar_y + 14}" text-anchor="end" fill="#596273" font-family="${FONT}" font-size="13">${lane.label}</text>
              <text x="${left}" y="${bar_y + 14}" fill="#596273" font-family="${MONO}" font-size="12">not run</text>`
          }
          const length = Math.max(3, (result[metric] / max) * width)
          const accent = best && best.lane.key === lane.key
          return `
            <text x="${left - 14}" y="${bar_y + 14}" text-anchor="end" fill="${lane.color}" font-family="${FONT}" font-size="14" font-weight="${accent ? 700 : 500}">${lane.label}</text>
            <rect x="${left}" y="${bar_y}" width="${length.toFixed(1)}" height="${bar_height}" rx="4" fill="${lane.color}" fill-opacity="${accent ? '0.95' : '0.42'}"/>
            <text x="${(left + length + 10).toFixed(1)}" y="${bar_y + 14}" fill="${accent ? '#f3f5f8' : '#b6bfcc'}" font-family="${MONO}" font-size="13">${format(result[metric])}</text>`
        })
        .join('')
      return `
        <text x="36" y="${y + 18}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(cell_name(cell))}</text>
        <text x="36" y="${y + 37}" fill="#8b95a5" font-family="${FONT}" font-size="12">${cell.conns} conns/proc · ${escape(cell.mode)}</text>
        ${bars}`
    })
    .join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 ${height}" width="1000" height="${height}" role="img" aria-label="${escape(title)}">${header(
    title,
    subtitle,
    height,
  )}
  ${body}
  ${footer(
    `${better === 'lower' ? 'Shorter is better' : 'Longer is better'}; bars are scaled per cell, absolute values are printed at the end. ${data.machine} · ${data.date} · ${data.config.servers} server procs × ${data.config.clients} clients × ${data.config.threads} threads · ${data.config.reps} reps, best.`,
    height - 26,
  )}
</svg>`
}

const ratio = (jsrex, peer, metric, better) => {
  if (!jsrex || !peer) return null
  return better === 'lower' ? peer[metric] / jsrex[metric] : jsrex[metric] / peer[metric]
}

const ratio_label = (value) => {
  if (value === null) return { text: '—', color: '#596273', note: 'no peer cell' }
  const winning = value > 1.05
  const parity = Math.abs(value - 1) <= 0.05
  const color = winning ? '#ff7a3d' : parity ? '#e0b341' : '#f2555a'
  const text = winning
    ? `${value.toFixed(value >= 10 ? 0 : 2)}×`
    : parity
      ? `parity`
      : `${(1 / value).toFixed(value >= 0.1 ? 2 : 1)}× back`
  return { text, color, note: '' }
}

const wins_svg = () => {
  const left = 210
  const column = 250
  const top = 150
  const row_height = 92
  const height = top + data.cells.length * row_height + 86
  const panels = [
    { metric: 'rps', better: 'higher', title: 'throughput', format: compact },
    { metric: 'cpu_us', better: 'lower', title: 'CPU / req', format: micros },
    { metric: 'p99_us', better: 'lower', title: 'p99 latency', format: micros },
  ]
  const heads = panels
    .map(
      (panel, index) => `
      <text x="${left + index * column}" y="${top - 18}" fill="#8b95a5" font-family="${FONT}" font-size="13" font-weight="600">${panel.title}</text>`,
    )
    .join('')
  const rows = data.cells
    .map((cell, index) => {
      const y = top + index * row_height
      const jsrex = pick(cell, 'jsrex')
      const cells = panels
        .map((panel, slot) => {
          const peer = peer_best(cell, panel.metric, panel.better)
          const value = ratio(jsrex, peer?.result, panel.metric, panel.better)
          const label = ratio_label(value)
          const x = left + slot * column
          return `
            <text x="${x}" y="${y + 10}" fill="${label.color}" font-family="${MONO}" font-size="17" font-weight="700">${escape(label.text)}</text>
            <text x="${x}" y="${y + 30}" fill="#8b95a5" font-family="${FONT}" font-size="11">vs ${peer ? peer.lane.label : 'no peer'}${jsrex ? ` · jsrex ${panel.format(jsrex[panel.metric])}` : ''}</text>`
        })
        .join('')
      return `
        <text x="36" y="${y + 12}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(cell_name(cell))}</text>
        <text x="36" y="${y + 31}" fill="#8b95a5" font-family="${FONT}" font-size="12">${cell.conns} conns · ${data.config.servers} procs</text>
        ${cells}`
    })
    .join('')
  const ticks = ''
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 ${height}" width="1000" height="${height}" role="img" aria-label="jsrex headroom against the fastest of Bun and Deno">${header(
    'Headroom against the fastest of Bun and Deno',
    `same client, same cert, same body, whole machine · ${data.date}`,
    height,
  )}
  ${ticks}${heads}${rows}
  ${footer(
    'Ratios above 1× are wins (CPU and p99 are inverted so up is always better), each measured against the faster of Bun and Deno for that metric. Within 5% is shown as parity. Every cell sends identical bytes and headers on every lane.',
    height - 28,
  )}
</svg>`
}

writeFileSync(
  join(root, 'docs/benchmarks/bench-tls-rps.svg'),
  metric_svg({
    metric: 'rps',
    title: 'HTTPS/h1 throughput — jsrex vs Bun vs Deno',
    subtitle: 'keep-alive, ECDSA P-256, reusePort, whole 32-thread machine, identical client and body',
    format: compact,
    better: 'higher',
  }),
)
writeFileSync(
  join(root, 'docs/benchmarks/bench-tls-cpu.svg'),
  metric_svg({
    metric: 'cpu_us',
    title: 'Server CPU per request — the efficiency story',
    subtitle: 'user + system CPU of all server processes inside the measured window, per completed request',
    format: micros,
    better: 'lower',
  }),
)
writeFileSync(
  join(root, 'docs/benchmarks/bench-tls-p99.svg'),
  metric_svg({
    metric: 'p99_us',
    title: 'p99 latency — where the tail is decided',
    subtitle: 'same runs as the throughput cell; lower is better',
    format: micros,
    better: 'lower',
  }),
)
writeFileSync(join(root, 'docs/benchmarks/bench-tls-wins.svg'), wins_svg())
console.log('wrote docs/benchmarks/bench-tls-{rps,cpu,p99,wins}.svg')
