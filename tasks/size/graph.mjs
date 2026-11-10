#!/usr/bin/env node
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const source = resolve(process.argv[2] ?? join(root, 'docs', 'benchmarks', 'size.json'))
const output = resolve(process.argv[3] ?? join(root, 'docs', 'benchmarks', 'size.svg'))
const data = JSON.parse(readFileSync(source, 'utf8'))

const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"
const ENGINE_GROUPS = ['v8', 'icu', 'v8_inspector', 'simdutf', 'quickjs']
const ENGINE_LABELS = ['v8', 'icu', 'quickjs']
const VISIBLE_ROWS = 14
const LEFT = 222
const WIDTH = 480
const TOP = 112
const ROW = 22
const BAR = 14

const MIB = 1024 * 1024
const mib = (bytes) => `${(bytes / MIB).toFixed(1)} MiB`
const percent = (part, whole) => `${((part / whole) * 100).toFixed(1)}%`
const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const groups = data.symbols.groups
const total = data.symbols.total_bytes
const engine = ENGINE_GROUPS.reduce((sum, group) => sum + (groups[group] ?? 0), 0)
const engine_label = (groups.quickjs ?? 0) > 0 ? 'engine (QuickJS)' : 'engine (V8 + ICU)'
const is_engine = (label) => ENGINE_LABELS.includes(label) || label === engine_label
const ranked = Object.entries(groups)
  .sort((a, b) => b[1] - a[1])
  .slice(0, VISIBLE_ROWS - 1)
const rows = [...ranked, [engine_label, engine, true]]
const max = Math.max(...rows.map(([, bytes]) => bytes))

const header = `
  <rect width="100%" height="100%" fill="#0b0d10"/>
  <rect x="1" y="1" width="958" height="498" fill="#0f1319" stroke="#1d232c" rx="16"/>
  <text x="40" y="58" fill="#f3f5f8" font-family="${FONT}" font-size="28" font-weight="700">What the release binary is made of</text>
  <text x="40" y="86" fill="#8b95a5" font-family="${FONT}" font-size="14">symbol bytes by crate · release with thin LTO · ${mib(data.raw_bytes)} on disk, ${mib(data.stripped_bytes)} once stripped</text>`

const bar = (label, bytes, y, highlighted) => {
  const length = (bytes / max) * WIDTH
  const accent = is_engine(label)
  const color = highlighted ? '#ff7a3d' : accent ? '#ffa26b' : '#4b5563'
  const opacity = highlighted ? '1' : accent ? '0.85' : '0.7'
  const labelFill = highlighted ? '#ffb07a' : accent ? '#e8cbb8' : '#aeb7c4'
  const weight = highlighted ? 700 : 500
  const value = highlighted ? `${mib(bytes)} · ${percent(bytes, total)} of symbols` : `${mib(bytes)} · ${percent(bytes, total)}`
  return `
    <text x="${LEFT - 16}" y="${y + 11}" text-anchor="end" fill="${labelFill}" font-family="${MONO}" font-size="12.5" font-weight="${weight}">${escape(label)}</text>
    <rect x="${LEFT}" y="${y}" width="${Math.max(length, 2).toFixed(1)}" height="${BAR}" rx="4" fill="${color}" fill-opacity="${opacity}"/>
    <text x="${(LEFT + length + 10).toFixed(1)}" y="${y + 11}" fill="${highlighted ? '#ffb07a' : '#8b95a5'}" font-family="${MONO}" font-size="11.5">${value}</text>`
}

const body = rows
  .map(([label, bytes, highlighted], index) => bar(label, bytes, TOP + index * ROW, highlighted === true))
  .join('')

const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 500" width="960" height="500" role="img" aria-label="Release binary size attributed by crate">${header}
  ${body}
  <text x="40" y="462" fill="#697383" font-family="${FONT}" font-size="12">commit ${escape(data.provenance.commit)} · binary sha256 ${escape(data.provenance.sha256.slice(0, 12))} · ${mib(total)} attributed of ${mib(data.raw_bytes)} raw</text>
  <text x="40" y="482" fill="#697383" font-family="${FONT}" font-size="12">symbol attribution is approximate: generics, inlined and duplicated code land on whichever symbol the linker kept</text>
</svg>`

writeFileSync(output, svg)
console.log(`wrote ${relative(root, output)}`)
