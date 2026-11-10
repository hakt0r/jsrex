import { env, readFile, remove, writeFile } from '../../io.js'

const POLL_MS = 25
const TAIL_LINES = 400
const as_empty = () => ''
const noop = () => {}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const temp_dir = () => env('TMPDIR') ?? '/tmp'

const tail = (text) => {
  const lines = text.split('\n')
  return (lines.length > TAIL_LINES ? lines.slice(-TAIL_LINES) : lines).join('\n').trimEnd()
}

let counter = 0

export const create_logs = () => {
  counter += 1
  const base = temp_dir() + '/jsrex-mcp-' + Date.now().toString(36) + '-' + counter
  return {
    stdout: base + '.out',
    stderr: base + '.err',
  }
}

export const remove_logs = async (logs) => {
  await remove(logs.stdout).catch(noop)
  await remove(logs.stderr).catch(noop)
}

const read_one = (path) => readFile(path, { encoding: 'utf-8' }).catch(as_empty)

export const read_logs = async (logs, clear = false) => {
  const stdout = await read_one(logs.stdout)
  const stderr = await read_one(logs.stderr)
  if (clear) {
    await writeFile(logs.stdout, '').catch(noop)
    await writeFile(logs.stderr, '').catch(noop)
  }
  return { stdout: tail(stdout), stderr: tail(stderr) }
}

export const wait_for_line = async (path, pattern, timeoutMs) => {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    const match = pattern.exec(await read_one(path))
    if (match !== null) return match
    if (Date.now() >= deadline) return null
    await sleep(POLL_MS)
  }
}
