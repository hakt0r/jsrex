import { debug_tools } from './tools/debug.js'
import { docs_tools } from './tools/docs.js'
import { probe_tools } from './tools/probe.js'
import { reload_tools } from './tools/reload.js'
import { runner_tools } from './tools/runner.js'

export const list_tools = () => [...runner_tools, ...debug_tools, ...docs_tools, ...probe_tools, ...reload_tools]
