import { error, text } from '../result.js'

const the_error = (value) => value

const reload_tool = async (_params, state) => {
  if (typeof state.hooks?.reload !== 'function') return error('this server cannot relaunch itself')
  const outcome = await Promise.resolve().then(() => state.hooks.reload()).catch(the_error)
  if (outcome instanceof Error) return error(outcome.message)
  return text('reloaded ' + outcome)
}

export const reload_tools = [
  {
    schema: {
      name: 'jsrex_mcp_reload',
      description:
        'Re-exec the MCP server in place (same pid and stdio descriptors), reloading edited js/rt/mcp code from disk. The editor connection survives.',
      inputSchema: { type: 'object', properties: {}, additionalProperties: false },
    },
    run: reload_tool,
  },
]
