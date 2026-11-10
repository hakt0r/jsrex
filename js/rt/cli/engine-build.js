import { env, remove } from '../io.js'
import { which } from '../os.js'
import { Command } from '../process.js'

const TRIPLES = {
  x86_64: 'x86_64-unknown-linux-gnu',
  amd64: 'x86_64-unknown-linux-gnu',
  aarch64: 'aarch64-unknown-linux-gnu',
  arm64: 'aarch64-unknown-linux-gnu',
}

const ARTIFACT_DIRTY_PATHS = ['js', 'crates', 'vendor', 'Cargo.toml', 'Cargo.lock']
const STRIP_TOOLS = ['llvm-strip', 'strip']
const GLIBC_FLOOR = env('JSREX_GLIBC_FLOOR') ?? '2.31'
const ZIGBUILD = 'cargo-zigbuild'
const TEXT = { encoding: 'utf-8' }
const the_error = (error) => error
const shq = (value) => "'" + String(value).replace(/'/g, "'\\''") + "'"

export const triple_of = (arch) => TRIPLES[arch] ?? null

export const repo_root = async (cwd) => {
  const result = await run(['-C', cwd, 'rev-parse', '--show-toplevel']).catch(the_error)
  if (result instanceof Error || !result.success) throw new Error('deploy engine: not inside a git repository')
  return result.stdout.trim()
}

export const build_artifacts = async (arches, options = {}) => {
  const cwd = options.cwd ?? env('PWD') ?? '.'
  const root = options.root ?? (await repo_root(cwd))
  const ref = options.ref ?? 'HEAD'
  const source = await source_of(root, ref)
  const out_dir = options.outDir ?? (await temp_dir())
  const artifacts = {}
  const short = await shortref(root, ref)
  try {
    for (const arch of arches) {
      const triple = require_triple(arch)
      const dir = await build_one(triple, source.path, root, short)
      artifacts[arch] = await stage_artifact(dir, arch, out_dir, source.path, triple, short)
    }
    return { artifacts, shortref: short, cleanup: () => cleanup(source, out_dir, root) }
  } catch (error) {
    await cleanup(source, out_dir, root)
    throw error
  }
}

const source_of = async (root, ref) => {
  const head = await rev(root, 'HEAD')
  const target = await rev(root, ref)
  const dirty = await git(root, ['status', '--porcelain', '--', ...ARTIFACT_DIRTY_PATHS])
  if (target === head && dirty.trim() === '') return { path: root, worktree: null }
  const worktree = await temp_dir()
  await remove(worktree, { recursive: true })
  await git(root, ['worktree', 'add', '--detach', worktree, ref])
  console.log('deploy engine: building ' + ref + ' from a clean worktree')
  return { path: worktree, worktree }
}

const build_one = async (triple, source, root, build_id) => {
  if (which(ZIGBUILD) === null) throw new Error('deploy engine: ' + ZIGBUILD + ' is required (cargo install --locked cargo-zigbuild)')
  const manifest = source + '/Cargo.toml'
  const target_dir = (source.worktree === null ? root : source.path) + '/target'
  const build_env = { CARGO_TARGET_DIR: target_dir, JREX_BUILD_ID: build_id }
  console.log('deploy engine: building ' + triple + ' with ' + ZIGBUILD + ' (glibc ' + GLIBC_FLOOR + ')')
  await cargo(build_env, ['zigbuild', '--release', '-p', 'rt-cli', '--target', triple + '.' + GLIBC_FLOOR, '--manifest-path', manifest])
  return target_dir + '/' + triple + '/release/jsrex'
}

const stage_artifact = async (built, arch, out_dir, source_root, triple, build_id) => {
  const staged = out_dir + '/jsrex-' + arch
  await status('cp', [built, staged])
  await strip(staged)
  await stage_modules(source_root, arch, staged, triple, build_id)
  return staged
}

const stage_modules = async (source_root, arch, staged, triple, build_id) => {
  const script = source_root + '/scripts/modules.sh'
  if (!(await exists(script))) throw new Error('deploy engine: ' + script + ' is missing (commit scripts/modules.sh)')
  const env = { JREX_BUILD_ID: build_id, JSREX_MODULE_TARGET: triple, JSREX_MODULE_GLIBC: GLIBC_FLOOR }
  const result = await new Command('sh', { args: [script, 'release', staged + '.modules'], cwd: source_root, env, stdout: 'inherit', stderr: 'inherit' }).status().catch(the_error)
  if (result instanceof Error || !result.success) throw new Error('deploy engine: module build failed for ' + arch)
}

const exists = async (path) => {
  const result = await status('sh', ['-c', 'test -e ' + shq(path)]).catch(the_error)
  return !(result instanceof Error) && result.success
}

const cargo = async (build_env, args) => {
  const child = new Command('cargo', { args, env: build_env, stdout: 'inherit', stderr: 'inherit' }).spawn()
  const result = await child.status.catch(the_error)
  if (result instanceof Error) throw new Error('deploy engine: cargo failed: ' + result.message)
  if (!result.success) throw new Error('deploy engine: cargo ' + args[0] + ' failed')
}

const strip = async (file) => {
  for (const tool of STRIP_TOOLS) {
    const result = await status(tool, ['--strip-all', file]).catch(the_error)
    if (!(result instanceof Error) && result.success) return
  }
  throw new Error('deploy engine: no working strip tool')
}

const rev = async (root, ref) => (await git(root, ['rev-parse', ref])).trim()

const shortref = async (root, ref) => (await git(root, ['rev-parse', '--short', ref])).trim()

const git = async (root, args) => {
  const result = await run(['-C', root, ...args]).catch(the_error)
  if (result instanceof Error) throw new Error('deploy engine: git is not available')
  if (!result.success) throw new Error('deploy engine: git ' + args[0] + ' failed')
  return result.stdout
}

const run = (args) => new Command('git', { args, stdout: TEXT, stderr: TEXT }).output()

const status = (prog, args) => new Command(prog, { args }).status()

const temp_dir = async () =>
  (await new Command('mktemp', { args: ['-d'], stdout: TEXT, stderr: TEXT }).output()).stdout.trim()

const require_triple = (arch) => {
  const triple = triple_of(arch)
  if (triple === null) throw new Error('deploy engine: unsupported arch ' + arch)
  return triple
}

const cleanup = async (source, out_dir, root) => {
  if (source.worktree !== null) {
    const dropped = await git(root, ['worktree', 'remove', '--force', source.worktree]).catch(the_error)
    if (dropped instanceof Error) await remove(source.worktree, { recursive: true }).catch(the_error)
  }
  await remove(out_dir, { recursive: true }).catch(the_error)
}
