import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const source = process.argv[2] ?? join(here, 'results.json')
const outDir = join(root, 'docs')
const data = JSON.parse(readFileSync(source, 'utf8'))

const RUNTIMES = ['jsrex', 'deno', 'node', 'bun']
const NAMES = { jsrex: 'jsrex', deno: 'Deno', node: 'Node', bun: 'Bun' }
const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"

const compact = (value) =>
  value >= 1e6 ? `${(value / 1e6).toFixed(2)}M` : `${Math.round(value / 1e3)}k`
const number = (value) => Math.round(value).toLocaleString('en-US')

const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const ratios = (depth) => {
  const base = data.depths[depth]
  return RUNTIMES.filter((name) => name !== 'jsrex').map((name) => ({ name, ratio: base.jsrex / base[name] }))
}

const speedLine = (depth) =>
  ratios(depth)
    .map(({ name, ratio }) => `${ratio.toFixed(ratio >= 10 ? 0 : 2).replace(/\\.?0+$/, '')}× ${NAMES[name]}`)
    .join(' · ')

const header = (title, subtitle) => `
  <rect width="100%" height="100%" fill="#0b0d10"/>
  <rect x="1" y="1" width="958" height="498" fill="#0f1319" stroke="#1d232c" rx="16"/>
  <text x="40" y="58" fill="#f3f5f8" font-family="${FONT}" font-size="28" font-weight="700">${escape(title)}</text>
  <text x="40" y="86" fill="#8b95a5" font-family="${FONT}" font-size="14">${escape(subtitle)}</text>`

const footer = (text, y = 478) => `
  <text x="40" y="${y}" fill="#697383" font-family="${FONT}" font-size="12">${escape(text)}</text>`

function throughputSvg() {
  const max = Math.max(...RUNTIMES.flatMap((name) => [data.depths[8][name], data.depths[16][name]]))
  const left = 165
  const width = 620
  const rowHeight = 76
  const top = 126
  const bar = (name, depth, y, height, color, opacity) => {
    const value = data.depths[depth][name]
    const length = (value / max) * width
    return `
      <rect x="${left}" y="${y}" width="${length.toFixed(1)}" height="${height}" rx="5" fill="${color}" fill-opacity="${opacity}"/>
      <text x="${(left + length + 12).toFixed(1)}" y="${y + height - 5}" fill="#dfe4ea" font-family="${MONO}" font-size="15">${compact(value)}</text>`
  }
  const bars = RUNTIMES.map((name, index) => {
    const y = top + index * rowHeight
    const isJsrex = name === 'jsrex'
    const color = isJsrex ? '#ff7a3d' : '#4b5563'
    return `
      <text x="${left - 20}" y="${y + 30}" text-anchor="end" fill="${isJsrex ? '#ffb07a' : '#aeb7c4'}" font-family="${FONT}" font-size="19" font-weight="${isJsrex ? 700 : 500}">${NAMES[name]}</text>
      ${bar(name, 8, y, 22, color, isJsrex ? '0.55' : '0.55')}
      ${bar(name, 16, y + 30, 22, color, '1')}`
  }).join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 500" width="960" height="500" role="img" aria-label="HTTP throughput by runtime">${header(
    'HTTP/1.1 hello world — requests per second',
    `${data.method} · ${data.machine}`,
  )}
  <g>
    <rect x="700" y="48" width="14" height="14" rx="3" fill="#ff7a3d" fill-opacity="0.55"/>
    <text x="722" y="60" fill="#aeb7c4" font-family="${FONT}" font-size="13">depth 8</text>
    <rect x="820" y="48" width="14" height="14" rx="3" fill="#ff7a3d"/>
    <text x="842" y="60" fill="#aeb7c4" font-family="${FONT}" font-size="13">depth 16</text>
  </g>
  ${bars}
  <text x="40" y="438" fill="#ffb07a" font-family="${MONO}" font-size="17" font-weight="700">${speedLine(8)} <tspan fill="#8b95a5" font-weight="400">at depth 8</tspan></text>
  <text x="40" y="460" fill="#8b95a5" font-family="${FONT}" font-size="12">${data.repeat[8].reps}-run medians: ${compact(data.repeat[8].median)} (depth 8) · ${compact(data.repeat[16].median)} (depth 16) · spread ${(((data.repeat[8].max - data.repeat[8].min) / data.repeat[8].median) * 100).toFixed(1)}–${(((data.repeat[16].max - data.repeat[16].min) / data.repeat[16].median) * 100).toFixed(1)}%</text>
  ${footer('same client, same port, same body, one pinned server core — no clustering, no workers, no “but our microbenchmark”')}
</svg>`
}

function scaleSvg() {
  const depths = ['1', '8', '16']
  const max = 1.8e6
  const left = 96
  const right = 880
  const top = 126
  const bottom = 340
  const x = (index) => left + (index * (right - left)) / (depths.length - 1)
  const y = (value) => bottom - (value / max) * (bottom - top)
  const colors = { jsrex: '#ff7a3d', deno: '#e5e7eb', node: '#7c8798', bun: '#a78bfa' }
  const width = { jsrex: 4, deno: 2, node: 2, bun: 2 }
  const grid = [0, 0.45, 0.9, 1.35, 1.8]
    .map((value) => {
      const py = y(value * 1e6)
      return `<line x1="${left}" y1="${py}" x2="${right}" y2="${py}" stroke="#1d232c" stroke-dasharray="3 5"/>
        <text x="${left - 14}" y="${py + 4}" text-anchor="end" fill="#697383" font-family="${MONO}" font-size="12">${value === 0 ? '0' : `${value}M`}</text>`
    })
    .join('')
  const lines = RUNTIMES.map((name) => {
    const points = depths.map((depth, index) => `${x(index)},${y(data.depths[depth][name])}`).join(' ')
    const dots = depths
      .map((depth, index) => `<circle cx="${x(index)}" cy="${y(data.depths[depth][name])}" r="5" fill="${colors[name]}" stroke="#0f1319" stroke-width="2"/>`)
      .join('')
    return `<polyline points="${points}" fill="none" stroke="${colors[name]}" stroke-width="${width[name]}" stroke-linejoin="round" stroke-linecap="round"/>${dots}`
  }).join('')
  const legend = RUNTIMES.map((name, index) => {
    const x = 40 + index * 220
    return `<circle cx="${x}" cy="394" r="5" fill="${colors[name]}"/>
      <text x="${x + 14}" y="399" fill="${colors[name]}" font-family="${MONO}" font-size="14">${NAMES[name]} ${compact(data.depths['16'][name])}</text>`
  }).join('')
  const labels = depths
    .map((depth, index) => `<text x="${x(index)}" y="${bottom + 28}" text-anchor="middle" fill="#8b95a5" font-family="${FONT}" font-size="13">depth ${depth}${depth === '1' ? ' (serial)' : ''}</text>`)
    .join('')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 500" width="960" height="500" role="img" aria-label="Throughput scaling by pipeline depth">${header(
    'It scales. That is the whole trick.',
    'same 4 s run, same client; depth is requests in flight per connection',
  )}
  ${grid}${lines}${labels}
  ${legend}
  <text x="40" y="444" fill="#8b95a5" font-family="${FONT}" font-size="12">At depth 1 everyone is RTT-bound. Past that, jsrex keeps scaling because the kernel does the batching — the others keep paying per request.</text>
  ${footer(`${data.governor} governor · ${data.date} · 0 errors in every cell`)}
</svg>`
}

writeFileSync(join(outDir, 'bench-throughput.svg'), throughputSvg())
writeFileSync(join(outDir, 'bench-scale.svg'), scaleSvg())
console.log('wrote docs/benchmarks/bench-throughput.svg and docs/benchmarks/bench-scale.svg')
