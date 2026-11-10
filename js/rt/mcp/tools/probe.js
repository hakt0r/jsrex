import { bounded, render } from './exec.js'
import { error, text } from '../result.js'

const PROBE_TIMEOUT = 30_000

const options = (params) => {
  const args = []
  if (typeof params.node === 'string' && params.node !== '') args.push('--node', params.node)
  if (typeof params.to === 'string' && params.to !== '') args.push('--to', params.to)
  if (typeof params.token === 'string' && params.token !== '') args.push('--token', params.token)
  if (typeof params.tokenEnv === 'string' && params.tokenEnv !== '') args.push('--token-env', params.tokenEnv)
  if (typeof params.root === 'string' && params.root !== '') args.push('--root', params.root)
  if (Number.isFinite(params.ttlMs)) args.push('--ttl', String(Math.trunc(params.ttlMs)))
  return args
}

const probe_tool = async (params, state) => {
  const verb = params.verb === 'health' ? 'health' : 'status'
  const result = await bounded(state, [verb, ...options(params), '--json'], params, PROBE_TIMEOUT)
  if (result instanceof Error) return error(result.message)
  const body = result.stdout.trim()
  return result.success ? text(body) : error(body === '' ? result.stderr.trim() : body)
}

export const probe_tools = [
  {
    schema: {
      name: 'jsrex_probe',
      description:
        'Inject a temporary health or status probe into a live jsrex deploy node and return its JSON report.',
      inputSchema: {
        type: 'object',
        properties: {
          verb: { type: 'string', enum: ['health', 'status'], description: 'probe to inject' },
          node: { type: 'string', description: 'a configured node name' },
          to: { type: 'string', description: 'an explicit endpoint URL' },
          token: { type: 'string', description: 'bearer token' },
          tokenEnv: { type: 'string', description: 'environment variable holding the bearer token' },
          root: { type: 'string', description: 'endpoint mount path' },
          ttlMs: { type: 'number', description: 'probe lifetime in milliseconds' },
          timeoutMs: { type: 'number', description: 'timeout in milliseconds' },
        },
        required: ['verb'],
        additionalProperties: false,
      },
    },
    run: probe_tool,
  },
]
