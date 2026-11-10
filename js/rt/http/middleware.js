// rt:http middleware — a plain onion over { request, response, state, signal }.
//
// preware → middleware → postware; every step may short-circuit with a Response.
// No registration and no globals: `pipeline` is pure configuration.

import { Response } from '../net/response.js'

const TEXT_HEADERS = { 'content-type': 'text/plain; charset=utf-8' }
const MISSING_RESPONSE = 'rt:http/middleware: the chain finished without a Response'

const isThenable = (value) => value != null && typeof value.then === 'function'

const missingResponse = () =>
  new Response(`${MISSING_RESPONSE}\n`, { status: 500, headers: TEXT_HEADERS })

const asResponse = (value, context) => {
  if (value instanceof Response) {
    context.response = value
    return value
  }
  return context.response instanceof Response ? context.response : missingResponse()
}

const resolveResponse = (value, context) =>
  isThenable(value) ? value.then((resolved) => asResponse(resolved, context)) : asResponse(value, context)

const once = (run) => {
  let started = false
  let result
  return () => {
    if (started) return result
    started = true
    result = run()
    return result
  }
}

const continueOr = (value, next) => {
  if (isThenable(value)) return value.then((resolved) => continueOr(resolved, next))
  return value === undefined ? next() : value
}

const run = (steps, context, index, terminal) => {
  if (index === steps.length) return terminal(context)
  const next = once(() => run(steps, context, index + 1, terminal))
  return continueOr(steps[index](context, next), next)
}

const terminalFor = (handler) => (context) =>
  resolveResponse(handler ? handler(context.request) : undefined, context)

const chainOf = (chain) => (chain.length === 1 && Array.isArray(chain[0]) ? chain[0] : chain)

const contextFor = (request) => ({
  request,
  response: undefined,
  state: {},
  signal: request?.signal ?? null,
})

const applyPost = (fn, context, response) => resolveResponse(fn(context, response), context)

export const preware = (fn) => (context) => fn(context)

export const middleware = (fn) => (context, next) => fn(context, next)

export const postware = (fn) => (context, next) => {
  const response = next()
  return isThenable(response)
    ? response.then((resolved) => applyPost(fn, context, resolved))
    : applyPost(fn, context, response)
}

export function compose(...chain) {
  const steps = chainOf(chain).map((step) => assertStep(step))
  return (request, next) =>
    Promise.resolve().then(() => {
      const context = contextFor(request)
      return resolveResponse(run(steps, context, 0, terminalFor(next)), context)
    })
}

export function pipeline({ preware: pre = [], middleware: mid = [], postware: post = [] } = {}) {
  const steps = [...pre.map(preware), ...mid.map(middleware), ...post.map(postware)]
  return (handler) => {
    assertHandler(handler)
    const chain = compose(steps)
    return (request) => chain(request, handler)
  }
}

function assertStep(step) {
  if (typeof step !== 'function') throw new TypeError('rt:http/middleware: every chain step must be a function')
  return step
}

function assertHandler(handler) {
  if (typeof handler !== 'function') throw new TypeError('rt:http/middleware: handler must be a function')
}
