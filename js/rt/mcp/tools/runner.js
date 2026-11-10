import { bounded, render } from './exec.js'
import { error, text } from '../result.js'

const EVAL_TIMEOUT = 60_000
const RUN_TIMEOUT = 120_000
const TEST_TIMEOUT = 180_000
const MAX_FAILURES = 20

const the_error = (value) => value

const eval_tool = async (params, state) => {
  const code = String(params.code ?? '')
  if (code.trim() === '') return error('jsrex_eval needs JavaScript source')
  const result = await bounded(state, ['eval', code], params, EVAL_TIMEOUT)
  if (result instanceof Error) return error(result.message)
  if (result.success && result.stdout.trim() === '') return text('(no output)')
  return render(result)
}

const run_tool = async (params, state) => {
  const entry = String(params.entry ?? '')
  if (entry === '') return error('jsrex_run needs an entry module')
  const extra = Array.isArray(params.args) ? params.args.map(String) : []
  return render(await bounded(state, ['run', entry, ...extra], params, RUN_TIMEOUT))
}

const failures = (report) => {
  const out = []
  for (const file of report.files ?? []) {
    for (const test of file.tests ?? []) {
      if (test.status === 'failed') out.push({ file: file.file, test })
      if (out.length >= MAX_FAILURES) return out
    }
  }
  return out
}

const failure_line = ({ file, test }) => {
  const name = (file ? file + ' > ' : '') + test.name
  const message = test.error?.message ?? test.error?.stack ?? '(no message)'
  return 'FAIL ' + name + '\n  ' + String(message).replace(/\n/g, '\n  ')
}

const summarize = (report) => {
  const counts = report.counts ?? {}
  const lines = [
    'files ' + (counts.files ?? 0) + ', passed ' + (counts.passed ?? 0) + ', failed ' + (counts.failed ?? 0) +
      ', skipped ' + (counts.skipped ?? 0) + ', todo ' + (counts.todo ?? 0),
    'duration ' + Math.round(report.duration ?? 0) + 'ms',
  ]
  const broken = failures(report)
  if (broken.length > 0) lines.push('', ...broken.map(failure_line))
  if ((report.counts?.failedFiles ?? 0) > broken.length) lines.push('', '… more failing files')
  return lines.join('\n')
}

const report_of = (stdout) => {
  try {
    return JSON.parse(stdout)
  } catch {
    return null
  }
}

const test_tool = async (params, state) => {
  const paths = Array.isArray(params.paths) ? params.paths.map(String) : []
  const command = ['test', ...paths]
  if (typeof params.filter === 'string' && params.filter !== '') command.push('--filter', params.filter)
  if (params.bail === true) command.push('--bail')
  if (Number.isFinite(params.perTestTimeoutMs)) command.push('--timeout', String(Math.trunc(params.perTestTimeoutMs)))
  command.push('--json')
  const result = await bounded(state, command, params, TEST_TIMEOUT).catch(the_error)
  if (result instanceof Error) return error(result.message)
  const report = report_of(result.stdout)
  if (report === null) return render(result)
  const summary = summarize(report)
  return report.success === false ? error(summary) : text(summary)
}

const schema = (name, description, properties, required = []) => ({
  name,
  description,
  inputSchema: { type: 'object', properties, required, additionalProperties: false },
})

const source = {
  type: 'string',
  description: 'JavaScript source to evaluate; top-level await is supported',
}
const entry = { type: 'string', description: 'entry module path' }
const cwd = { type: 'string', description: 'working directory (default: the server cwd)' }
const timeout = { type: 'number', description: 'timeout in milliseconds' }

export const runner_tools = [
  {
    schema: schema('jsrex_eval', 'Evaluate JavaScript in a fresh jsrex process and return its output.', {
      code: source,
      cwd,
      timeoutMs: timeout,
    }, ['code']),
    run: eval_tool,
  },
  {
    schema: schema('jsrex_run', 'Run a module in a fresh jsrex process and return its output and exit code.', {
      entry,
      args: { type: 'array', items: { type: 'string' }, description: 'arguments after the entry' },
      cwd,
      timeoutMs: timeout,
    }, ['entry']),
    run: run_tool,
  },
  {
    schema: schema('jsrex_test', 'Run test files and return a structured pass/fail summary.', {
      paths: {
        type: 'array',
        items: { type: 'string' },
        description: 'test files or directories (default: project discovery)',
      },
      filter: { type: 'string', description: 'only run tests whose full name contains this text' },
      bail: { type: 'boolean', description: 'stop after the first failure' },
      perTestTimeoutMs: { type: 'number', description: 'per-test timeout in milliseconds' },
      cwd,
      timeoutMs: timeout,
    }),
    run: test_tool,
  },
]
