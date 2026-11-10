#!/usr/bin/env node
import { readFile, readdir } from 'node:fs/promises'
import { existsSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const apiDir = join(root, 'docs/api')
const jsDir = join(root, 'js/rt')

const INTERNAL = new Set(['boot'])

const MODULE_SOURCE = {
  audio: 'web/audio.js',
  gpu: 'web/gpu.js',
  'test-runner': 'test/runner.js',
}

const SCOPES = new Set(['api', 'guides', 'deploy', 'data', 'internals', 'benchmarks'])
const ROOT_PAGES = new Set(['README.md', 'getting-started.md'])

const IMPORTANT = new Set([
  'std', 'signals', 'io', 'os', 'net', 'http', 'cells', 'process',
  'async', 'workers', 'web', 'ui', 'deploy', 'secrets',
])

const errors = []
const warnings = []

const read = (path) => readFile(path, 'utf8')
const exists = (path) => existsSync(path)

const exportPatterns = [
  /^export\s+(?:async\s+)?(?:function|class|const|let|var)\s+([A-Za-z_$][\w$]*)/gm,
  /^export\s*\{([^}]*)\}/gm,
]

const exportedNames = (source) => {
  const names = new Set()
  for (const pattern of exportPatterns) {
    for (const match of source.matchAll(pattern)) {
      if (pattern === exportPatterns[0]) {
        names.add(match[1])
        continue
      }
      if (match[1].includes(' as ')) {
        for (const part of match[1].split(',')) {
          const alias = part.split(/\bas\b/).pop().trim()
          if (/^[A-Za-z_$][\w$]*$/.test(alias)) names.add(alias)
        }
        continue
      }
      for (const part of match[1].split(',')) {
        const name = part.trim()
        if (/^[A-Za-z_$][\w$]*$/.test(name)) names.add(name)
      }
    }
  }
  return [...names]
}

const moduleFiles = async () => {
  const entries = await readdir(jsDir)
  return entries
    .filter((name) => name.endsWith('.js'))
    .map((name) => name.slice(0, -3))
    .filter((name) => !INTERNAL.has(name))
    .sort()
}

const moduleExports = async (name) => {
  const source = await read(join(jsDir, MODULE_SOURCE[name] ?? `${name}.js`))
  return { names: exportedNames(source), wildcard: /^export\s+\*\s+from/m.test(source) }
}

const pageFiles = async () => {
  const entries = await readdir(apiDir)
  return entries.filter((name) => name.endsWith('.md')).sort()
}

const mentions = (text, name) => new RegExp(`(^|[^\\w$])${name.replace(/\$/g, '\\$')}([^\\w$]|$)`).test(text)

const checkModules = async () => {
  const modules = await moduleFiles()
  const pages = await pageFiles()
  const documented = new Set(pages.map((page) => page.slice(0, -3)))

  for (const name of modules) {
    if (!documented.has(name)) errors.push(`missing page docs/api/${name}.md for js/rt/${name}.js`)
  }

  for (const name of documented) {
    if (name === 'README' || name === 'test-runner') continue
    if (MODULE_SOURCE[name] !== undefined) continue
    if (!modules.includes(name)) errors.push(`docs/api/${name}.md has no js/rt/${name}.js`)
  }

  for (const name of modules) {
    const { names, wildcard } = await moduleExports(name)
    if (names.length === 0) continue
    const text = await read(join(apiDir, `${name}.md`)).catch(() => '')
    if (text === '') continue
    const found = names.filter((exportName) => mentions(text, exportName))
    if (found.length === 0) {
      errors.push(`docs/api/${name}.md mentions none of its exports (${names.slice(0, 6).join(', ')})`)
    }
    if (wildcard) continue
    const missing = names.filter((exportName) => !mentions(text, exportName))
    if (missing.length === 0) continue
    const level = IMPORTANT.has(name) ? errors : warnings
    level.push(`docs/api/${name}.md does not mention: ${missing.join(', ')}`)
  }
}

const linkPattern = /!?\[[^\]]*\]\(([^)]+)\)/g

const headingSlug = (line) =>
  line
    .replace(/^#+\s*/, '')
    .toLowerCase()
    .replace(/<[^>]+>/g, '')
    .replace(/[^\w\s-]/g, '')
    .trim()
    .replace(/\s+/g, '-')

const anchorsOf = (text) => {
  const anchors = new Set()
  for (const line of text.split('\n')) if (line.startsWith('#')) anchors.add(headingSlug(line))
  return anchors
}

const markdownFiles = async (dir) => {
  const out = []
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...(await markdownFiles(path)))
    else if (entry.name.endsWith('.md')) out.push(path)
  }
  return out
}

const checkLinks = async () => {
  const files = await markdownFiles(join(root, 'docs'))
  files.push(join(root, 'README.md'), join(root, 'contracts.md'))
  for (const file of files) {
    const text = await read(file)
    for (const match of text.matchAll(linkPattern)) {
      const target = match[1].trim()
      if (/^(https?:|mailto:|tel:|#)/.test(target)) continue
      const [rawPath, anchor = ''] = target.split('#')
      const path = resolve(dirname(file), rawPath)
      if (!exists(path)) {
        errors.push(`${relative(root, file)}: broken link ${target}`)
        continue
      }
      if (anchor === '' || !path.endsWith('.md')) continue
      const anchors = anchorsOf(await read(path))
      if (!anchors.has(anchor)) {
        warnings.push(`${relative(root, file)}: anchor #${anchor} not found in ${relative(root, path)}`)
      }
    }
  }
}

const report = (label, list) => {
  if (list.length === 0) return
  console.log(`\n${label} (${list.length})`)
  for (const line of list) console.log(`  - ${line}`)
}

const checkLayout = async () => {
  for (const entry of await readdir(join(root, 'docs'), { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!SCOPES.has(entry.name)) errors.push(`docs/${entry.name}/ is not a known scope (${[...SCOPES].join(', ')})`)
      continue
    }
    if (entry.name.endsWith('.md') && !ROOT_PAGES.has(entry.name)) {
      warnings.push(`docs/${entry.name} sits at the docs root; move it into a scope`)
    }
  }
}

await checkModules()
await checkLayout()
await checkLinks()

report('errors', errors)
report('warnings', warnings)

if (errors.length > 0) process.exit(1)
console.log('\ndocs: ok — every js/rt module has a page and every link resolves')
