// The animated module dashboard: every artifact downloads at once, each row
// shows its own bar, and the aggregate speed/ETA is Kalman-filtered.

import { appendFile, env } from '../../io.js'
import { Command } from '../../process.js'
import { bar, bytes as humanBytes, duration, percent, rate } from './bar.js'
import { downloadOne } from './fetch.js'
import { prepare, saveManifest, saveModule } from './install.js'
import { SpeedFilter, eta, remaining } from './kalman.js'

const STDOUT = '/dev/tty'
const ESC = '\x1b['
const RESET = `${ESC}0m`
const DIM = `${ESC}2m`
const BOLD = `${ESC}1m`
const CYAN = `${ESC}36m`
const GREEN = `${ESC}32m`
const RED = `${ESC}31m`
const TEXT = { encoding: 'utf-8' }
const the_error = (error) => error

const now = () => performance.now()
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
let queue = Promise.resolve()
const write = (text) => {
  queue = queue.then(() => appendFile(STDOUT, text)).catch(() => {})
  return queue
}

const is_tty = async () => {
  if (env('JSREX_TUI') === '1') return true
  const result = await new Command('sh', {
    args: ['-c', 'test -t 1'],
    stdout: 'inherit',
    stderr: 'inherit',
  })
    .status()
    .catch(the_error)
  return !(result instanceof Error) && result.success
}

const terminal = async () => {
  const result = await new Command('stty', { args: ['size'], stdout: TEXT, stderr: TEXT })
    .output()
    .catch(the_error)
  if (result instanceof Error || !result.success) return { columns: 96, rows: 30 }
  const [rows, columns] = result.stdout.trim().split(/\s+/).map(Number)
  if (!Number.isFinite(rows) || !Number.isFinite(columns)) return { columns: 96, rows: 30 }
  return { columns: Math.max(columns, 60), rows: Math.max(rows, 12) }
}

const enter = () => write(`${ESC}?1049h${ESC}?25l${ESC}H${ESC}2J`)
const leave = () => write(`${ESC}?25h${ESC}?1049l`)

const clip = (text, width) => {
  const value = String(text)
  return value.length <= width ? value : `${value.slice(0, Math.max(width - 1, 0))}…`
}

const paint = (color, text) => `${color}${text}${RESET}`

const line = (text) => `${text}${ESC}K\n`

const status_of = (state) => {
  if (state.error) return paint(RED, '✗ failed')
  if (state.done) return paint(GREEN, '✓ done')
  return paint(CYAN, '▸ running')
}

const row = (state, columns) => {
  const width = Math.max(columns - 62, 10)
  const ratio = state.total > 0 ? state.received / state.total : state.done ? 1 : 0
  const name = clip(state.entry.specifier, 15).padEnd(15)
  const filled = paint(state.done ? GREEN : CYAN, bar(ratio, width))
  const amount = state.total > 0 ? `${percent(ratio)} ${humanBytes(state.total)}` : humanBytes(state.received)
  const speed = state.done ? '' : rate(state.filter.speed)
  return line(`  ${name} ${filled} ${amount.padEnd(20)} ${speed.padEnd(11)} ${status_of(state)}`)
}

export const frame = (states, aggregate, columns, rows) => {
  const received = states.reduce((sum, state) => sum + state.received, 0)
  const total = states.reduce((sum, state) => sum + state.total, 0)
  const known = states.every((state) => state.done || state.total > 0)
  const ratio = known && total > 0 ? received / total : 0
  const width = Math.max(columns - 62, 10)
  const left = known && total > 0 ? remaining(total, received) : 0
  const wait = known ? duration(eta(left, aggregate.speed)) : '—'
  const header = `${BOLD}jsrex modules${RESET} ${DIM}· parallel download · ${states.length} artifact${
    states.length === 1 ? '' : 's'
  }${RESET}`
  const summary = `  ${paint(CYAN, bar(ratio, width))} ${
    known && total > 0 ? percent(ratio) : '—'
  }  ${humanBytes(received).padStart(9)} ${DIM}/${RESET} ${
    known && total > 0 ? humanBytes(total) : '?'
  }  ${paint(GREEN, rate(aggregate.speed))}  ${DIM}ETA${RESET} ${wait}`
  const visible = states.slice(0, Math.max(rows - 6, 1))
  const hidden = states.length - visible.length
  const more = hidden > 0 ? line(`  ${DIM}… ${hidden} more${RESET}`) : ''
  return `${ESC}H${line(header)}${line(summary)}${line('')}${visible
    .map((state) => row(state, columns))
    .join('')}${more}${ESC}0J`
}

export const run = async ({ base, buildId, dir, chosen, packages = [] }) => {
  if (!(await is_tty())) return false
  const { columns, rows } = await terminal()
  const states = chosen.map((entry) => ({
    entry,
    received: 0,
    total: 0,
    delta: 0,
    done: false,
    error: null,
    filter: new SpeedFilter(),
  }))
  const aggregate = new SpeedFilter()
  let previous = now()
  const started = now()

  const tick = () => {
    const moment = now()
    const step = Math.max((moment - previous) / 1000, 1e-3)
    previous = moment
    let delta = 0
    for (const state of states) {
      delta += state.delta
      state.filter.update(state.delta / step, step)
      state.delta = 0
    }
    aggregate.update(delta / step, step)
    write(frame(states, aggregate, columns, rows))
  }

  const timer = setInterval(tick, 100)
  await enter()
  tick()
  try {
    await prepare(dir)
    await Promise.all(
      states.map(async (state) => {
        try {
          const { bytes } = await downloadOne(state.entry, base, (delta, received, total) => {
            state.delta += delta
            state.received = received
            state.total = total
          })
          await saveModule(dir, state.entry, bytes)
          state.done = true
        } catch (error) {
          state.error = error instanceof Error ? error.message : String(error)
        }
      }),
    )
    await saveManifest(
      dir,
      buildId,
      states.filter((state) => !state.error).map((state) => state.entry),
      packages,
    )
    tick()
    await delay(180)
  } finally {
    clearInterval(timer)
    await leave()
  }

  const failed = states.filter((state) => state.error)
  if (failed.length > 0)
    throw new Error(failed.map((state) => `${state.entry.specifier}: ${state.error}`).join('; '))
  const elapsed = Math.max((now() - started) / 1000, 0.001)
  const total = states.reduce((sum, state) => sum + state.total, 0)
  console.log(
    `installed ${states.map((state) => state.entry.specifier).join(', ')} in ${duration(
      elapsed,
    )} (${rate(total / elapsed)})`,
  )
  return true
}
