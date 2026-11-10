import { Command } from '../../process.js'
import { error, text } from '../result.js'

const DEFAULT_TIMEOUT = 60_000
const TEXT = { encoding: 'utf-8' }
const the_error = (value) => value

const timeout = (params, fallback) =>
  Number.isFinite(params.timeoutMs) ? Math.max(1000, params.timeoutMs) : fallback

export const bounded = async (state, command, params, fallback = DEFAULT_TIMEOUT) => {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), timeout(params, fallback))
  const result = await new Command(state.options.bin, {
    args: command,
    cwd: params.cwd ?? state.options.cwd,
    stdout: TEXT,
    stderr: TEXT,
    signal: controller.signal,
  }).output().catch(the_error)
  clearTimeout(timer)
  if (result instanceof Error) return result
  return { ...result, aborted: controller.signal.aborted }
}

export const exit_line = (result) => 'exit ' + (result.code ?? 'signal ' + result.signal)

export const render = (result) => {
  if (result instanceof Error) return error(result.message)
  const parts = [exit_line(result)]
  if (result.aborted) parts.push('(stopped after the timeout)')
  if (result.stdout.trim() !== '') parts.push(result.stdout.trimEnd())
  if (result.stderr.trim() !== '') parts.push('stderr:\n' + result.stderr.trimEnd())
  return result.success ? text(parts.join('\n\n')) : error(parts.join('\n\n'))
}
