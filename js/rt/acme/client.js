import { fetch } from '../http/fetch.js'
import { sign } from './jws.js'

const JOSE = 'application/jose+json'
const NONCE_HEADER = 'replay-nonce'
const as_empty = () => ''

const problem = async (response) => {
  const body = await response.text().catch(as_empty)
  const detail = body === '' ? response.statusText : body
  const error = new Error(`acme: ${response.status} ${detail}`)
  error.status = response.status
  return error
}

export async function get_json(url) {
  const response = await fetch(url)
  if (!response.ok) throw await problem(response)
  return response.json()
}

export function create_client({ directory, account }) {
  const state = { nonce: null, tail: Promise.resolve() }
  const next_nonce = async () => {
    if (state.nonce) return state.nonce
    const response = await fetch(directory.newNonce, { method: 'HEAD' })
    if (!response.ok) throw await problem(response)
    return response.headers.get(NONCE_HEADER)
  }
  const send_once = async (url, payload, { jwk = false, text = false } = {}) => {
    const nonce = await next_nonce()
    const kid = jwk ? null : account.kid
    const body = await sign(account.key, account.jwk, { url, payload, nonce, kid })
    const response = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': JOSE },
      body,
    })
    state.nonce = response.headers.get(NONCE_HEADER)
    if (!response.ok) throw await problem(response)
    return { response, value: text ? await response.text() : await response.json() }
  }
  const send = async (url, payload, options = {}) => {
    const attempt = () => send_once(url, payload, options)
    const recover = async (error) => {
      if (error?.status !== 400 || !/badNonce/.test(error.message)) throw error
      state.nonce = null
      return attempt()
    }
    const run = state.tail.then(attempt, attempt).catch(recover)
    state.tail = run.then(
      () => undefined,
      () => undefined,
    )
    return run
  }
  return {
    directory,
    post: (url, payload) => send(url, payload),
    post_with_jwk: (url, payload) => send(url, payload, { jwk: true }),
    post_as_get: (url) => send(url, null),
    post_as_get_text: (url) => send(url, null, { text: true }),
  }
}
