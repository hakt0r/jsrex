#!/usr/bin/env node
import { createHash } from 'node:crypto'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = join(here, '..', '..')
const DEFAULT_BINARY = join(root, 'target', 'release', 'jsrex')
const OUTPUT = join(root, 'docs', 'benchmarks', 'size.json')
const NM_ARGS = ['-C', '-S', '--size-sort', '--defined-only']
const REQUIRED_TOOLS = ['nm', 'readelf', 'strip']
const MAX_OUTPUT = 256 * 1024 * 1024

const OTHER = /^(void|bool|vtable|\(anonymous|anon\.|__)/
const QUICKJS_SYMBOL = /^(JS_|js_|lre_|bf_|lbuf_|qjs_|quickjs)/
const MERGES = [
  ['v8', (segment) => segment === 'v8' || segment === 'v8_inspector' || segment === 'simdutf' || segment.startsWith('v8_')],
  ['quickjs', (segment) => QUICKJS_SYMBOL.test(segment)],
  ['icu', (segment) => segment.startsWith('icudt') || segment.startsWith('icu_')],
  ['oxc', (segment) => segment.startsWith('oxc_')],
  ['aws-lc', (segment) => segment.startsWith('aws_lc_') || segment.startsWith('aws-lc-')],
]
const ENGINE_GROUPS = ['v8', 'quickjs', 'icu']
const KEEP_GROUPS = 40

const die = (message) => {
  console.error(`size: ${message}`)
  process.exit(1)
}

const tool_present = (tool) => spawnSync(tool, ['--version'], { stdio: 'ignore' }).status === 0

const require_tools = () => {
  const missing = REQUIRED_TOOLS.filter((tool) => !tool_present(tool))
  if (missing.length === 0) return
  die(`missing required tool(s): ${missing.join(', ')} — install binutils (nm, readelf, strip) or add them to PATH`)
}

const capture = (command, args, cwd = root) =>
  execFileSync(command, args, { cwd, encoding: 'utf8', maxBuffer: MAX_OUTPUT, stdio: ['ignore', 'pipe', 'pipe'] })

const capture_or_die = (command, args, hint) => {
  try {
    return capture(command, args)
  } catch (error) {
    const detail = String(error.stderr ?? error.message).trim()
    die(`${command} failed: ${detail}${hint ? ` — ${hint}` : ''}`)
  }
}

const sha256 = (path) => createHash('sha256').update(readFileSync(path)).digest('hex')

const stripped_bytes = (path) => {
  const dir = mkdtempSync(join(tmpdir(), 'jsrex-size-'))
  const probe = join(dir, 'jsrex')
  try {
    copyFileSync(path, probe)
    capture_or_die('strip', ['--strip-all', probe], 'cannot produce a stripped measurement')
    return statSync(probe).size
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const segment_of = (name) => {
  const clean = name.startsWith('<') ? name.slice(1) : name
  const head = clean.split(/\s+/)[0]
  if (OTHER.test(head)) return 'other'
  return clean.split('::')[0]
}

const group_of = (name) => {
  const segment = segment_of(name)
  const merge = MERGES.find(([, matches]) => matches(segment))
  return merge ? merge[0] : segment
}

const parse_symbols = (text) => {
  const groups = {}
  let total = 0
  for (const line of text.split('\n')) {
    const parts = line.trim().split(/\s+/)
    if (parts.length < 4) continue
    const bytes = Number.parseInt(parts[1], 16)
    if (!Number.isFinite(bytes)) continue
    const group = group_of(parts.slice(3).join(' '))
    groups[group] = (groups[group] ?? 0) + bytes
    total += bytes
  }
  if (total === 0) die('no symbols found — the binary is stripped; measure an unstripped build (strip = "none")')
  return { groups, total }
}

const parse_sections = (text) => {
  const sections = {}
  const pattern = /\[\s*\d+\]\s+(\S+)\s+\S+\s+[0-9a-f]+\s+[0-9a-f]+\s+([0-9a-f]+)/
  for (const line of text.split('\n')) {
    const match = pattern.exec(line)
    if (!match) continue
    const bytes = Number.parseInt(match[2], 16)
    if (bytes > 0) sections[match[1]] = bytes
  }
  return sections
}

const sum_sections = (sections, predicate) =>
  Object.entries(sections).reduce((sum, [name, bytes]) => (predicate(name) ? sum + bytes : sum), 0)

const totals_of = (sections) => ({
  data: sum_sections(sections, (name) => name.startsWith('.data')),
  debug: sum_sections(sections, (name) => name.startsWith('.debug_')),
  eh_frame: sum_sections(sections, (name) => name === '.eh_frame' || name === '.eh_frame_hdr'),
  rodata: sections['.rodata'] ?? 0,
  symtab: sum_sections(sections, (name) => name === '.symtab' || name === '.strtab'),
  text: sections['.text'] ?? 0,
})

const engine_of = (groups) => {
  const bytes = ENGINE_GROUPS.reduce((sum, group) => sum + (groups[group] ?? 0), 0)
  return { bytes, groups: ENGINE_GROUPS }
}

const keep_groups = (groups) => {
  const ranked = Object.entries(groups).sort(([, left], [, right]) => right - left)
  const kept = Object.fromEntries(ranked.slice(0, KEEP_GROUPS))
  const remaining = ranked.slice(KEEP_GROUPS)
  return {
    groups: kept,
    groups_count: ranked.length,
    kept: KEEP_GROUPS,
    tail_bytes: remaining.reduce((sum, [, bytes]) => sum + bytes, 0),
    tail_groups: remaining.length,
  }
}

const commit_of = () => {
  try {
    return capture('git', ['rev-parse', '--short', 'HEAD']).trim()
  } catch {
    return 'unknown'
  }
}

const sort_deep = (value) => {
  if (Array.isArray(value)) return value.map(sort_deep)
  if (value === null || typeof value !== 'object') return value
  const keys = Object.keys(value).sort()
  return Object.fromEntries(keys.map((key) => [key, sort_deep(value[key])]))
}

const write_json = (record, output) => {
  writeFileSync(output, `${JSON.stringify(sort_deep(record), null, 2)}\n`)
  console.log(`wrote ${relative(root, output)}`)
}

const main = () => {
  require_tools()
  const binary = resolve(process.argv[2] ?? DEFAULT_BINARY)
  const output = resolve(process.argv[3] ?? OUTPUT)
  const exists = statSync(binary, { throwIfNoEntry: false })
  if (!exists) die(`binary not found: ${binary} — build with \`cargo build --release -p rt-cli\` or pass a path`)

  const sections = parse_sections(capture_or_die('readelf', ['-SW', binary], 'is this an ELF binary?'))
  const symbols = parse_symbols(capture_or_die('nm', [...NM_ARGS, binary], 'is the binary stripped?'))
  const totals = totals_of(sections)
  const engine = engine_of(symbols.groups)

  write_json({
    binary: relative(root, binary),
    engine: { ...engine, share: engine.bytes / symbols.total },
    provenance: {
      bytes: exists.size,
      command: `nm ${NM_ARGS.join(' ')} ${relative(root, binary)}`,
      commit: commit_of(),
      mtime: exists.mtime.toISOString(),
      sha256: sha256(binary),
    },
    raw_bytes: exists.size,
    sections,
    stripped_bytes: stripped_bytes(binary),
    symbols: { ...keep_groups(symbols.groups), total_bytes: symbols.total },
    totals,
  }, output)
}

main()
