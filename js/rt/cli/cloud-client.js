// Shared cloud CLI request helpers.
import { fetch } from '../http.js'

export const the_error = (error) => error

export const require_option = (value, name) => {
  if (typeof value !== 'string' || value === '') throw new Error('cloud: ' + name + ' is required')
  return value
}

export const auth_headers = (token) => ({ authorization: 'Bearer ' + token })

export const endpoint_of = (ctx, path) => ctx.endpoint + path

export const send = async (ctx, path, init) => {
  const response = await fetch(endpoint_of(ctx, path), {
    ...init,
    headers: { ...auth_headers(ctx.token), ...(init.headers ?? {}) },
  })
  if (!response.ok) throw await failure(response)
  return response
}

export const failure = async (response) => {
  const text = await response.text().catch(as_empty)
  return new Error('cloud: ' + response.status + ' ' + text)
}

export const print_json = (value) => console.log(JSON.stringify(value, null, 2))

const as_empty = () => ''
