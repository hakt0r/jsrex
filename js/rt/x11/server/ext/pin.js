// Cooperative pins keep an asynchronous import, export or readback from
// releasing the descriptor and GPU image it is still reading.

export const pin = (record) => {
  if (record === null || record === undefined) return null
  record.pins = (record.pins ?? 0) + 1
  return null
}

export const unpin = (record) => {
  if (record === null || record === undefined || !(record.pins > 0)) return null
  record.pins -= 1
  if (record.pins > 0) return null
  const finish = record.releaseWhenFree
  if (typeof finish !== 'function') return null
  record.releaseWhenFree = null
  finish()
  return null
}

export const with_pin = (record, task) => {
  pin(record)
  return Promise.resolve().then(task).then(
    (value) => {
      unpin(record)
      return value
    },
    (error) => {
      unpin(record)
      throw error
    },
  )
}
