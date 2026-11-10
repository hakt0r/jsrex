// Smoke test for the rt:http middleware primitive (pure JS, no engine).

import { test, assert } from 'test:runner'
import { Response } from '../rt/net/response.js'
import { compose, middleware, pipeline, postware, preware } from '../rt/http/middleware.js'

const request = { url: 'http://example.test/', signal: null }


await test('runs preware, middleware, handler and postware in onion order', async () => {
  const order = []
  const chain = pipeline({
    preware: [(context) => { order.push('pre') }],
    middleware: [
      async (context, next) => {
        order.push('mid-in')
        const response = await next()
        order.push('mid-out')
        return response
      },
    ],
    postware: [
      (context, response) => { order.push('post-outer'); return response },
      (context, response) => { order.push('post-inner'); return response },
    ],
  })(() => {
    order.push('handler')
    return Response.text('ok')
  })

  const response = await chain(request)

  assert.equal(response.status, 200)
  assert.deepEqual(order, ['pre', 'mid-in', 'handler', 'post-inner', 'post-outer', 'mid-out'])
})

await test('short-circuits and skips inner middleware and the handler', async () => {
  const ran = []
  const chain = compose(
    preware(() => { ran.push('pre') }),
    (context) => Response.text('stopped'),
    (context, next) => { ran.push('inner'); return next() },
  )

  const response = await chain(request, () => {
    ran.push('handler')
    return Response.text('handler')
  })

  assert.equal(await response.text(), 'stopped')
  assert.deepEqual(ran, ['pre'])
})

await test('postware replaces the terminal response', async () => {
  const chain = pipeline({
    postware: [(context, response) => new Response('rewritten', { status: 201 })],
  })(() => Response.text('original'))

  const response = await chain(request)

  assert.equal(response.status, 201)
  assert.equal(await response.text(), 'rewritten')
})

await test('async middleware shares state with later phases', async () => {
  const chain = pipeline({
    middleware: [
      async (context, next) => {
        await Promise.resolve()
        context.state.user = 'ada'
        return next()
      },
      (context, next) => {
        context.state.seen = context.state.user
        return next()
      },
    ],
    postware: [(context) => Response.json({ user: context.state.seen })],
  })(() => Response.text('ok'))

  const response = await chain(request)

  assert.deepEqual(await response.json(), { user: 'ada' })
})

await test('terminal handler may return a Response directly', async () => {
  const chain = pipeline()(() => Response.text('direct', { status: 202 }))
  const response = await chain(request)

  assert.equal(response.status, 202)
  assert.equal(await response.text(), 'direct')
})

await test('a missing response becomes a clear 500', async () => {
  const chain = pipeline()(() => undefined)
  const response = await chain(request)

  assert.equal(response.status, 500)
  assert.match(await response.text(), /finished without a Response/)
})

await test('middleware errors propagate', async () => {
  const boom = new Error('boom')
  const chain = pipeline({
    middleware: [async () => { throw boom }],
  })(() => Response.text('never'))

  await assert.rejects(chain(request), (error) => error === boom)
})

await test('compose accepts a single chain array', async () => {
  const chain = compose([middleware((context, next) => next())])
  const response = await chain(request, () => Response.text('array'))

  assert.equal(await response.text(), 'array')
})
