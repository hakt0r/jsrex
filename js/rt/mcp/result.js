const LIMIT = 60_000

const truncation = (dropped) => '\n… truncated ' + dropped + ' chars'

export const clip = (value, limit = LIMIT) => {
  const text = String(value)
  return text.length <= limit ? text : text.slice(0, limit) + truncation(text.length - limit)
}

export const text = (value) => ({ content: [{ type: 'text', text: clip(value) }] })

export const error = (message) => ({ content: [{ type: 'text', text: clip(message) }], isError: true })

export const json = (value) => text(JSON.stringify(value, null, 2))

export const from_error = (value) => error(value instanceof Error ? value.message : value)
