// Generate docs/benchmarks/bench-ws-depth.svg from ws-deep-results.json.
//
//   node scripts/bench/ws-depth-graph.mjs

import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const data = JSON.parse(readFileSync(join(here, 'ws-deep-results.json'), 'utf8'))

const RUNTIMES = ['jsrex', 'deno', 'bun', 'node']
const NAMES = { jsrex: 'jsrex', deno: 'Deno', bun: 'Bun', node: 'Node' }
const COLORS = { jsrex: '#ff7a3d', deno: '#e5e7eb', bun: '#a78bfa', node: '#7c8798' }
const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace'
const ROWS = [
  ['ws', '8', 'WS · depth 8'],
  ['ws', '32', 'WS · depth 32'],
  ['wss', '8', 'WSS · depth 8'],
  ['wss', '32', 'WSS · depth 32'],
  ['wss', '64', 'WSS · depth 64'],
]

const compact = (value) => {
  if (!Number.isFinite(value) || value <= 0) return '—'
  if (value >= 1e6) return `${(value / 1e6).toFixed(2)}M`
  if (value >= 1e3) return `${(value / 1e3).toFixed(1)}k`
  return String(Math.round(value))
}

const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const rows = () =>
  ROWS.map(([protocol, depth, label]) => {
    const values = data.depths[protocol][depth] ?? {}
    const max = Math.max(1, ...RUNTIMES.map((runtime) => values[runtime] ?? 0))
    return { label, values, max }
  })

function svg() {
  const left = 230
  const width = 650
  const row_height = 104
  const top = 128
  const all = rows()
  const height = top + all.length * row_height + 88
  const body = all
    .map((row, index) => {
      const y = top + index * row_height
      const bars = RUNTIMES.map((runtime, slot) => {
        const value = row.values[runtime] ?? 0
        const length = value > 0 ? Math.max(3, (value / row.max) * width) : 0
        return `
          <text x="${left - 16}" y="${y + slot * 20 + 14}" text-anchor="end" fill="${COLORS[runtime]}" font-family="${FONT}" font-size="14" font-weight="${runtime === 'jsrex' ? 700 : 500}">${NAMES[runtime]}</text>
          <rect x="${left}" y="${y + slot * 20}" width="${length.toFixed(1)}" height="16" rx="4" fill="${COLORS[runtime]}" fill-opacity="${runtime === 'jsrex' ? '0.95' : '0.5'}"/>
          <text x="${(left + length + 10).toFixed(1)}" y="${y + slot * 20 + 13}" fill="${value > 0 ? '#dfe4ea' : '#596273'}" font-family="${MONO}" font-size="13">${compact(value)}</text>`
      }).join('')
      return `
        <text x="36" y="${y + 19}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(row.label)}</text>
        ${bars}`
    })
    .join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 ${height}" width="1000" height="${height}" role="img" aria-label="WebSocket throughput by pipeline depth">`
    + `\n  <rect width="100%" height="100%" fill="#0b0d10"/>`
    + `\n  <rect x="1" y="1" width="998" height="${height - 2}" fill="#0f1319" stroke="#1d232c" rx="16"/>`
    + `\n  <text x="36" y="56" fill="#f3f5f8" font-family="${FONT}" font-size="27" font-weight="700">WebSocket throughput scales with pipelining</text>`
    + `\n  <text x="36" y="83" fill="#8b95a5" font-family="${FONT}" font-size="14">same client, same pinned server core; depth is messages in flight per connection</text>`
    + `\n  ${body}`
    + `\n  <text x="36" y="${height - 54}" fill="#ffb07a" font-family="${MONO}" font-size="14">At depth 32 jsrex leads every peer on WS; WSS reaches 773k and wins the 128-connection cell.</text>`
    + `\n  <text x="36" y="${height - 30}" fill="#697383" font-family="${FONT}" font-size="12">${escape(data.method)} · ${escape(data.date)}</text>`
    + `\n</svg>\n`
}

writeFileSync(join(root, 'docs/benchmarks/bench-ws-depth.svg'), svg())
console.log('wrote docs/benchmarks/bench-ws-depth.svg')
