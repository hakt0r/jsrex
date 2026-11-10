// Generate the protocol comparison SVGs from matrix-results.json.
//
//   node scripts/bench/protocol-graph.mjs
//   node scripts/bench/protocol-graph.mjs scripts/bench/matrix-results.baseline.json

import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const source = process.argv[2] ?? join(here, 'matrix-results.json')
const data = JSON.parse(readFileSync(source, 'utf8'))

const ORDER = ['h1', 'h2c', 'h2', 'tls', 'h3', 'ws', 'wss']
const RUNTIMES = ['jsrex', 'deno', 'bun', 'node']
const TARGETS = ['deno', 'bun']
const NAMES = { jsrex: 'jsrex', deno: 'Deno', bun: 'Bun', node: 'Node' }
const COLORS = { jsrex: '#ff7a3d', deno: '#e5e7eb', bun: '#a78bfa', node: '#7c8798' }
const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace'

const compact = (value) => {
  if (!Number.isFinite(value) || value <= 0) return '—'
  if (value >= 1e6) return `${(value / 1e6).toFixed(2)}M`
  if (value >= 1e3) return `${(value / 1e3).toFixed(1)}k`
  return String(Math.round(value))
}

const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const rows = () =>
  ORDER.filter((protocol) => data.protocols[protocol]).map((protocol) => {
    const entry = data.protocols[protocol]
    const runtimes = RUNTIMES.map((runtime) => ({ runtime, result: entry.runtimes[runtime] }))
    const supported = runtimes.filter(({ result }) => result?.supported && result.rps > 0)
    const max = Math.max(1, ...supported.map(({ result }) => result.rps))
    const target = supported.filter(({ runtime }) => TARGETS.includes(runtime)).sort((a, b) => b.result.rps - a.result.rps)[0]
    const competitor = target ?? supported.filter(({ runtime }) => runtime !== 'jsrex').sort((a, b) => b.result.rps - a.result.rps)[0]
    const jsrex = supported.find(({ runtime }) => runtime === 'jsrex')
    return {
      protocol,
      label: entry.label,
      runtimes,
      max,
      competitor,
      jsrex,
      ratio: jsrex && competitor ? jsrex.result.rps / competitor.result.rps : null,
    }
  })

const header = (title, subtitle) => `
  <rect width="100%" height="100%" fill="#0b0d10"/>
  <rect x="1" y="1" width="998" height="CALC_HEIGHT" fill="#0f1319" stroke="#1d232c" rx="16"/>
  <text x="36" y="56" fill="#f3f5f8" font-family="${FONT}" font-size="27" font-weight="700">${escape(title)}</text>
  <text x="36" y="83" fill="#8b95a5" font-family="${FONT}" font-size="14">${escape(subtitle)}</text>`

const footer = (text, y) => `
  <text x="36" y="${y}" fill="#697383" font-family="${FONT}" font-size="12">${escape(text)}</text>`

function protocol_svg() {
  const left = 250
  const width = 650
  const row_height = 100
  const top = 128
  const height = top + ORDER.length * row_height + 64
  const body = rows()
    .map((row, index) => {
      const y = top + index * row_height
      const bars = row.runtimes
        .map(({ runtime, result }, slot) => {
          const bar_y = y + slot * 20
          const supported = result?.supported && result.rps > 0
          const length = supported ? Math.max(3, (result.rps / row.max) * width) : 0
          const value = supported ? compact(result.rps) : result?.supported === false ? 'unsupported' : 'failed'
          return `
            <text x="${left - 16}" y="${bar_y + 14}" text-anchor="end" fill="${COLORS[runtime]}" font-family="${FONT}" font-size="14" font-weight="${runtime === 'jsrex' ? 700 : 500}">${NAMES[runtime]}</text>
            <rect x="${left}" y="${bar_y}" width="${length.toFixed(1)}" height="16" rx="4" fill="${COLORS[runtime]}" fill-opacity="${runtime === 'jsrex' ? '0.95' : '0.5'}"/>
            <text x="${(left + length + 10).toFixed(1)}" y="${bar_y + 13}" fill="${supported ? '#dfe4ea' : '#596273'}" font-family="${MONO}" font-size="13">${value}</text>`
        })
        .join('')
      return `
        <text x="36" y="${y + 19}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(row.protocol.toUpperCase())}</text>
        <text x="36" y="${y + 40}" fill="#8b95a5" font-family="${FONT}" font-size="12">${escape(row.label)}</text>
        ${bars}`
    })
    .join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 ${height}" width="1000" height="${height}" role="img" aria-label="Protocol throughput by runtime">${header(
    'Every protocol, same machine, same client',
    `${data.method} · ${data.machine}`,
  ).replace('CALC_HEIGHT', String(height - 2))}
  ${body}
  ${footer('Bars are scaled per protocol to its fastest runtime; absolute values are printed at the end of each bar.', height - 30)}
</svg>`
}

function wins_svg() {
  const left = 250
  const width = 500
  const row_height = 82
  const top = 132
  const height = top + ORDER.length * row_height + 76
  const max_ratio = Math.max(2, ...rows().map((row) => row.ratio ?? 0))
  const zero = left
  const unit = width / max_ratio
  const body = rows()
    .map((row, index) => {
      const y = top + index * row_height
      if (!row.ratio) {
        const note = row.jsrex ? 'only runtime with this protocol' : 'no supported peer or jsrex cell'
        return `
          <text x="36" y="${y + 22}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(row.protocol.toUpperCase())}</text>
          <text x="36" y="${y + 42}" fill="#8b95a5" font-family="${FONT}" font-size="12">${escape(note)}</text>`
      }
      const length = Math.abs(row.ratio) * unit
      const winning = row.ratio > 1.05
      const parity = Math.abs(row.ratio - 1) <= 0.05
      const color = winning ? '#ff7a3d' : parity ? '#e0b341' : '#f2555a'
      const label = winning
        ? `${row.ratio.toFixed(row.ratio >= 10 ? 0 : 2)}× faster than ${NAMES[row.competitor.runtime]}`
        : parity
          ? `parity with ${NAMES[row.competitor.runtime]} (${row.ratio.toFixed(2)}×)`
          : `${(1 / row.ratio).toFixed(row.ratio >= 0.1 ? 2 : 1)}× behind ${NAMES[row.competitor.runtime]}`
      return `
        <text x="36" y="${y + 22}" fill="#f3f5f8" font-family="${FONT}" font-size="17" font-weight="700">${escape(row.protocol.toUpperCase())}</text>
        <text x="36" y="${y + 42}" fill="#8b95a5" font-family="${FONT}" font-size="12">${escape(row.label)}</text>
        <rect x="${zero}" y="${y + 6}" width="${length.toFixed(1)}" height="28" rx="5" fill="${color}" fill-opacity="0.9"/>
        <text x="${zero + length + 12}" y="${y + 26}" fill="${color}" font-family="${MONO}" font-size="14">${escape(label)}</text>
        <text x="${zero}" y="${y + 52}" fill="#697383" font-family="${FONT}" font-size="11">jsrex ${compact(row.jsrex?.result.rps)} · best Deno/Bun peer ${compact(row.competitor?.result.rps)} (${NAMES[row.competitor.runtime]})</text>`
    })
    .join('')
  const ticks = [0, 1, 2, 4, 8, 16]
    .filter((tick) => tick <= max_ratio)
    .map((tick) => `
      <line x1="${zero + tick * unit}" y1="${top - 10}" x2="${zero + tick * unit}" y2="${top + ORDER.length * row_height - 8}" stroke="${tick === 1 ? '#ffb07a' : '#1d232c'}" stroke-dasharray="${tick === 1 ? '4 4' : '3 6'}"/>
      <text x="${zero + tick * unit}" y="${top - 18}" text-anchor="middle" fill="${tick === 1 ? '#ffb07a' : '#697383'}" font-family="${MONO}" font-size="11">${tick}×</text>`)
    .join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 ${height}" width="1000" height="${height}" role="img" aria-label="jsrex speedup over the fastest competitor by protocol">${header(
    'Protocol headroom',
    `jsrex through the same client, against the fastest Deno/Bun peer · ${data.date}`,
  ).replace('CALC_HEIGHT', String(height - 2))}
  ${ticks}
  ${body}
  ${footer(`1× is parity with the fastest Deno or Bun peer (within 5% is shown as parity). Node is a reference peer. ${data.governor} governor · 0 errors required.`, height - 26)}
</svg>`
}

writeFileSync(join(root, 'docs/benchmarks/bench-protocols.svg'), protocol_svg())
writeFileSync(join(root, 'docs/benchmarks/bench-wins.svg'), wins_svg())
console.log('wrote docs/benchmarks/bench-protocols.svg and docs/benchmarks/bench-wins.svg')
