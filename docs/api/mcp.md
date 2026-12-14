# `rt:mcp` — Model Context Protocol server

The JS side of `jsrex mcp`: a JSON-RPC 2.0 server over stdio that exposes the
runtime's tools and documentation as MCP resources. The Rust CLI only resolves
paths and starts `js/rt/mcp/main.js`.

```js
import { create_server } from 'rt:mcp'

const server = create_server({
  root: '/srv/app',
  bin: '/usr/local/bin/jsrex',
  cwd: '/srv/app',
  version: '1.0.0',
}, { reload: () => 'in place' })
```

## `create_server(options, hooks = {})`

Returns `{ receive(line), close() }`.

| Option | Meaning |
| --- | --- |
| `root` | Project root; docs resources are read from `root/docs` |
| `bin` | The `jsrex` executable the runner and probe tools invoke |
| `cwd` | Default working directory for tool commands |
| `version` | `serverInfo.version` reported by `initialize` |
| `hooks.reload` | Optional callback backing `jsrex_mcp_reload` |

`receive(line)` parses one JSON-RPC line and handles `initialize`, `ping`,
`tools/list`, `tools/call`, `resources/list`, `resources/read`,
`prompts/list` and the initialized/cancelled notifications. Responses are
written with [`write`](#write). `close()` closes every debug session owned by
the server.

The registered tools come from [`list_tools`](#list_tools): `jsrex_eval`,
`jsrex_run`, `jsrex_test`, the `jsrex_debug_*` session tools, `jsrex_docs`,
`jsrex_probe` and `jsrex_mcp_reload`. `main.js` reads stdio lines with
[`input`](#input) and runs the server until EOF.

## `list_tools()`

Returns the tool table as `[{ schema, run }]`, where `schema` is
`{ name, description, inputSchema }`. Each `run(params, state)` returns an MCP
result value built with the [result helpers](#result-helpers).

```js
for (const tool of list_tools()) console.log(tool.schema.name)
```

## `list_docs(options)` and `read_doc(options, topic)`

`list_docs` walks `root/docs` (up to two levels deep), skipping dotfiles, and
resolves to sorted resources:

```js
{ uri: 'jsrex://api/net.md', name: 'api/net.md', mimeType: 'text/markdown' }
```

`read_doc(options, topic)` accepts a topic such as `api/net` (the `.md` suffix is
optional), rejects unsafe path segments and resolves to the markdown text. A bad
topic or a read failure is returned as an `Error` value, not thrown.

```js
const docs = await list_docs({ root: '/srv/app' })
const page = await read_doc({ root: '/srv/app' }, 'api/net')
```

## `SCHEME`

The resource URI prefix, `'jsrex://'`.

## `input()` and `write(message)`

`input()` spawns a line reader over inherited stdin (`/bin/sh -c 'exec cat'`) and
returns `{ child, lines }`, where `lines` iterates incoming lines. `write(message)`
serializes one JSON-RPC message to stdout as a single line.

```js
const { child, lines } = input()
for await (const line of lines) await server.receive(line)
await server.close()
```

## Result helpers

| Export | Returns |
| --- | --- |
| `text(value)` | `{ content: [{ type: 'text', text: clip(value) }] }` |
| `error(message)` | The same content with `isError: true` |
| `json(value)` | `text(JSON.stringify(value, null, 2))` |
| `from_error(value)` | `error(value instanceof Error ? value.message : value)` |
| `clip(value, limit = 60_000)` | String form, truncated with a `… truncated N chars` suffix past `limit` |

## Wire helpers

| Export | Meaning |
| --- | --- |
| `parse(text)` | `JSON.parse`, or `null` for invalid JSON |
| `ok(id, result)` | `{ jsonrpc: '2.0', id, result }` |
| `fail(id, code, message, data)` | `{ jsonrpc: '2.0', id, error: { code, message, data? } }` |
| `PARSE_ERROR` | `-32700` |
| `INVALID_REQUEST` | `-32600` |
| `METHOD_NOT_FOUND` | `-32601` |
| `INVALID_PARAMS` | `-32602` |

## Notes

- `create_server` is transport-agnostic: pass it any line source and write the
  replies yourself when embedding it.
- The docs resource path is confined to `root/docs`; unsafe segments and
  non-`.md` topics return errors as values.
- The server instructions in `initialize` point MCP clients at `jsrex_docs`,
  `jsrex_eval`/`jsrex_run`, `jsrex_test` and the live debug tools.
