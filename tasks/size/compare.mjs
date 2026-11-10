#!/usr/bin/env node
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const v8Source = resolve(process.argv[2] ?? join(root, 'docs', 'benchmarks', 'size.json'))
const qjsSource = resolve(process.argv[3] ?? join(root, 'docs', 'benchmarks', 'size-quickjs.json'))
const output = resolve(process.argv[4] ?? join(root, 'docs', 'benchmarks', 'size-compare.svg'))

const v8 = JSON.parse(readFileSync(v8Source, 'utf8'))
const qjs = JSON.parse(readFileSync(qjsSource, 'utf8'))

const FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"
const MONO = "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"
const MIB = 1024 * 1024
const mib = (bytes) => {
  if (!bytes) return '—'
  const value = bytes / MIB
  return `${value < 1 ? value.toFixed(2) : value.toFixed(1)} MiB`
}
const pct = (part, whole) => `${((part / whole) * 100).toFixed(1)}%`
const escape = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
const amount = (value) => Math.max(value, 1.2)

const GROUPS = [
  ['v8', 'v8'],
  ['icu', 'icu'],
  ['quickjs', 'quickjs'],
  ['other', 'other'],
  ['oxc', 'oxc'],
  ['aws-lc', 'aws-lc'],
  ['rt_core', 'rt_core'],
  ['deno_core', 'deno_core'],
]

const group = (data, name) => data.symbols.groups[name] ?? 0
const max = Math.max(...GROUPS.flatMap(([name]) => [group(v8, name), group(qjs, name)]))

const chartLeft = 176
const chartWidth = 372
const rowHeight = 26
const chartTop = 176
const barHeight = 10
const panelLeft = 620

const length = (bytes) => (bytes / max) * chartWidth

const bar = (y, bytes, fill) => {
  const width = amount(length(bytes))
  return `<rect x="${chartLeft}" y="${y}" width="${width.toFixed(1)}" height="${barHeight}" rx="3" fill="${fill}" fill-opacity="0.9"/>`
}

const value = (y, bytes, fill) =>
  `<text x="${(chartLeft + length(bytes) + 10).toFixed(1)}" y="${y + 9}" fill="${fill}" font-family="${MONO}" font-size="10.5">${mib(bytes)}</text>`

const rows = GROUPS.map(([name, label], index) => {
  const top = chartTop + index * rowHeight
  return [
    `<text x="${chartLeft - 14}" y="${top + 12}" text-anchor="end" fill="#aeb7c4" font-family="${MONO}" font-size="12">${escape(label)}</text>`,
    bar(top, group(v8, name), '#ffa26b'),
    value(top, group(v8, name), '#8b95a5'),
    bar(top + 13, group(qjs, name), '#5eead4'),
    value(top + 13, group(qjs, name), '#8b95a5'),
  ].join('\n')
}).join('\n')

const v8Rest = v8.stripped_bytes - v8.engine.bytes
const qjsRest = qjs.stripped_bytes - qjs.engine.bytes
const deltaBytes = v8.stripped_bytes - qjs.stripped_bytes
const deltaDisk = v8.raw_bytes - qjs.raw_bytes
const deltaShare = (deltaBytes / v8.stripped_bytes) * 100

const panelRows = [
  ['stripped', mib(v8.stripped_bytes), mib(qjs.stripped_bytes)],
  ['on disk', mib(v8.raw_bytes), mib(qjs.raw_bytes)],
  ['engine', mib(v8.engine.bytes), mib(qjs.engine.bytes)],
  ['engine/str', pct(v8.engine.bytes, v8.stripped_bytes), pct(qjs.engine.bytes, qjs.stripped_bytes)],
  ['engine/sym', pct(v8.engine.bytes, v8.symbols.total_bytes), pct(qjs.engine.bytes, qjs.symbols.total_bytes)],
  ['.text', mib(v8.sections['.text']), mib(qjs.sections['.text'])],
  ['.rodata', mib(v8.sections['.rodata']), mib(qjs.sections['.rodata'])],
]

const panel = panelRows.map(([label, left, right], index) => {
  const y = chartTop + 22 + index * 22
  return `<text x="${panelLeft}" y="${y}" fill="#8b95a5" font-family="${MONO}" font-size="11.5">${escape(label)}</text>
    <text x="${panelLeft + 126}" y="${y}" text-anchor="end" fill="#e8cbb8" font-family="${MONO}" font-size="11.5">${escape(left)}</text>
    <text x="${panelLeft + 204}" y="${y}" text-anchor="end" fill="#9ce8dc" font-family="${MONO}" font-size="11.5">${escape(right)}</text>`
}).join('\n')

const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 460" width="880" height="460" role="img" aria-label="Release binary size: V8 versus QuickJS">
  <rect width="100%" height="100%" fill="#0b0d10"/>
  <rect x="1" y="1" width="878" height="458" fill="#0f1319" stroke="#1d232c" rx="16"/>
  <text x="36" y="52" fill="#f3f5f8" font-family="${FONT}" font-size="27" font-weight="700">One codebase, two engines</text>
  <text x="36" y="78" fill="#8b95a5" font-family="${FONT}" font-size="13.5">stripped release binary · same ops, same JavaScript · symbol bytes by crate</text>

  <text x="36" y="112" fill="#ffa26b" font-family="${MONO}" font-size="13" font-weight="700">V8</text>
  <text x="74" y="112" fill="#c9d1dc" font-family="${MONO}" font-size="13">${mib(v8.stripped_bytes)}</text>
  <text x="196" y="112" fill="#697383" font-family="${MONO}" font-size="11.5">${mib(v8.raw_bytes)} on disk</text>

  <text x="336" y="112" fill="#5eead4" font-family="${MONO}" font-size="13" font-weight="700">QuickJS</text>
  <text x="400" y="112" fill="#c9d1dc" font-family="${MONO}" font-size="13">${mib(qjs.stripped_bytes)}</text>
  <text x="486" y="112" fill="#697383" font-family="${MONO}" font-size="11.5">${mib(qjs.raw_bytes)} on disk</text>

  <text x="636" y="112" fill="#7ee787" font-family="${MONO}" font-size="13" font-weight="700">−${mib(deltaBytes)}</text>
  <text x="722" y="112" fill="#7ee787" font-family="${MONO}" font-size="11.5">−${deltaShare.toFixed(1)}% stripped</text>

  <rect x="${chartLeft}" y="134" width="11" height="11" rx="2" fill="#ffa26b" fill-opacity="0.9"/>
  <text x="${chartLeft + 18}" y="144" fill="#8b95a5" font-family="${FONT}" font-size="12">V8</text>
  <rect x="${chartLeft + 58}" y="134" width="11" height="11" rx="2" fill="#5eead4" fill-opacity="0.9"/>
  <text x="${chartLeft + 76}" y="144" fill="#8b95a5" font-family="${FONT}" font-size="12">QuickJS</text>

  ${rows}

  <line x1="${panelLeft - 24}" y1="${chartTop - 8}" x2="${panelLeft - 24}" y2="${chartTop + 174}" stroke="#1d232c"/>
  <text x="${panelLeft}" y="${chartTop + 4}" fill="#8b95a5" font-family="${FONT}" font-size="11" font-weight="600">TOTALS</text>
  <text x="${panelLeft + 126}" y="${chartTop + 4}" text-anchor="end" fill="#ffa26b" font-family="${FONT}" font-size="11" font-weight="600">V8</text>
  <text x="${panelLeft + 204}" y="${chartTop + 4}" text-anchor="end" fill="#5eead4" font-family="${FONT}" font-size="11" font-weight="600">QuickJS</text>
  ${panel}

  <text x="36" y="404" fill="#8b95a5" font-family="${MONO}" font-size="11.5">engine ${mib(v8.engine.bytes)} → ${mib(qjs.engine.bytes)} · everything else ${mib(v8Rest)} → ${mib(qjsRest)} · ${mib(deltaDisk)} less on disk</text>
  <text x="36" y="428" fill="#697383" font-family="${FONT}" font-size="11">commit ${escape(v8.provenance.commit)} · same source tree, two engine backends · symbol attribution is approximate</text>
</svg>`

writeFileSync(output, svg)
console.log(`wrote ${relative(root, output)}`)
