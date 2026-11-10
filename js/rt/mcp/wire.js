export const PARSE_ERROR = -32700
export const INVALID_REQUEST = -32600
export const METHOD_NOT_FOUND = -32601
export const INVALID_PARAMS = -32602

export const ok = (id, result) => ({ jsonrpc: '2.0', id, result })

export const fail = (id, code, message, data) => {
  const error = { code, message }
  if (data !== undefined) error.data = data
  return { jsonrpc: '2.0', id, error }
}

export const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}
