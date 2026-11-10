# Middleware

`rt:http` exports a small onion for request handling: **preware → middleware →
postware**. It is configuration, not a registry: importing the module registers
nothing, mutates nothing, and starts no listener.

```js
import { middleware, pipeline, postware, preware } from 'rt:http'
```

## Exports

| Export | Shape | Role |
| --- | --- | --- |
| `compose(...steps)` | `(request, next?) => Promise<Response>` | Build a chain from steps (rest args or one array). |
| `preware(fn)` | `fn(context)` | Runs before the chain. Return a `Response` to stop. |
| `middleware(fn)` | `fn(context, next)` | Classic onion step. Return a `Response` to stop, or `next()`. |
| `postware(fn)` | `fn(context, response)` | Runs on the way out and returns the response to use. |
| `pipeline(options)` | `(handler) => (request) => Promise<Response>` | Compose the three phases around a terminal `handler`. |

`compose` takes classic `(context, next)` steps, so the adapters are optional
when you already have that shape.

`pipeline` accepts `{ preware = [], middleware = [], postware = [] }` and returns
a function that wraps a terminal `(request) => Response | Promise<Response>`.
The wrapped function matches `serve(config, handler)` and
`router.fallback(handler)` directly.

## Context

Every request gets a fresh context shared by the whole chain:

```js
{ request, response, state, signal }
```

| Field | Meaning |
| --- | --- |
| `request` | The incoming request. |
| `response` | Set by the terminal handler; postware replace it. |
| `state` | A fresh plain object for per-request values. |
| `signal` | `request.signal ?? null`. |

`state` is the only coordination channel: middleware writes to it, postware
reads it. There is no ambient/global state.

## Ordering

Phases nest in the order they are listed:

```text
preware[0] → preware[1] → middleware[0] → middleware[1] → handler
                                                            │
postware[1] ← postware[0] ←────────────── unwind ───────────┘
```

Preware and middleware run in list order. Postware run on the way out, so the
**last-listed postware runs first** and the first-listed runs last
(outermost-last). Each postware sees the response produced by everything
downstream of it.

A middleware may act after `next()`:

```js
const timing = middleware(async (context, next) => {
  const started = Date.now()
  const response = await next()
  context.state.ms = Date.now() - started
  return response
})
```

## Short-circuiting

Returning a `Response` from a preware or middleware ends the chain immediately:
remaining middleware, the terminal handler, and inner postware do not run. This
is how auth, rate limits, redirects and `OPTIONS` preflights stay cheap.

```js
const auth = preware((context) => {
  if (context.request.headers.get('authorization') !== 'Bearer secret')
    return new Response('forbidden\n', { status: 403 })
})
```

Returning `undefined` continues. The terminal handler must eventually produce a
`Response`; if nothing does, the chain returns a `500` with the body
`rt:http/middleware: the chain finished without a Response`.

Errors are not swallowed. A throw or rejection in any step propagates to the
server, which maps it to a `500`, so cleanup belongs in `.finally()`.

## Composing a deploy node

`deployServe` installs `options.fallback ?? apps.handler` after the `routes`
callback runs. To wrap an app table, pass the composed handler as `fallback`:

```js
import { openApps } from 'rt:apps'
import { deployServe } from 'rt:deploy'
import { Response } from 'rt:net'
import { middleware, pipeline, postware } from 'rt:http'

const apps = await openApps({ root: '/srv/apps' })

const timing = middleware(async (context, next) => {
  const started = Date.now()
  const response = await next()
  context.state.ms = Date.now() - started
  return response
})

const header = postware((context, response) => {
  response.headers.set('x-response-time', `${context.state.ms}ms`)
  return response
})

const node = await deployServe({
  root: '/srv/apps',
  apps,
  routes: (router) => router.get('/health', () => Response.text('ok\n')),
  fallback: pipeline({ middleware: [timing], postware: [header] })(apps.handler),
})
```

When you own the router instead of `deployServe`, install the same wrapped
handler directly as the fallback:

```js
import { router, serve } from 'rt:net'

const routes = router()
routes.get('/health', () => Response.text('ok\n'))
routes.fallback(pipeline({ middleware: [timing], postware: [header] })(apps.handler))

serve({ port: 8080 }, routes.handler)
```

## Two-line usage

```js
const handler = pipeline({ middleware: [timing], postware: [header] })(() => Response.text('ok\n'))
await handler(request) // => Response
```
