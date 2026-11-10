function installStructuredClone(globalThis) {
  const TRANSFERABLES = new Map()
  const NON_CLONEABLE = [
    'Request',
    'Response',
    'Headers',
    'ServerWebSocket',
    'UdpSocket',
    'WebSocket',
    'EventSource',
  ]

  const registerTransferable = (constructor, hook) => TRANSFERABLES.set(constructor, hook)

  // Transfers are validated first (duplicates, detached buffers, closed ports,
  // non-transferable objects), prepared during the walk, and committed only
  // after the whole walk succeeds — a value that fails to clone leaves every
  // source object untouched (matches Chromium; see the structuredClone steps).
  const structuredClone = (value, options = {}) => {
    const transfers = collectTransfers(options?.transfer)
    const cloned = cloneValue(value, new Map(), transfers)
    commitTransfers(transfers)
    return cloned
  }

  const collectTransfers = (list) => {
    const entries = new Map()
    const ordered = []
    for (const item of list ?? []) {
      if (entries.has(item)) throwDataClone()
      const entry = transferEntry(item)
      entries.set(item, entry)
      ordered.push(entry)
    }
    return { entries, ordered }
  }

  const transferEntry = (item) => {
    if (item instanceof ArrayBuffer) {
      if (item.detached) throwDataClone()
      return { value: item, buffer: true }
    }
    const hook = transferHook(item)
    if (hook === undefined || !hook.canTransfer(item)) throwDataClone()
    return { value: item, hook, prepared: hook.prepare(item) }
  }

  const transferHook = (value) => {
    if (value === null || typeof value !== 'object') return undefined
    for (const [constructor, hook] of TRANSFERABLES) {
      if (value instanceof constructor) return hook
    }
    return undefined
  }

  const throwDataClone = () => {
    throw new DOMException('The object could not be cloned.', 'DataCloneError')
  }

  const commitTransfers = ({ ordered }) => {
    for (const transfer of ordered) {
      if (transfer.buffer) detachBuffer(transfer.value)
      else transfer.prepared.commit()
    }
  }

  const detachBuffer = (buffer) => {
    if (typeof buffer.transfer === 'function') buffer.transfer()
    else if (typeof buffer.transferToFixedLength === 'function') buffer.transferToFixedLength()
  }

  const cloneValue = (value, seen, transfers) => {
    if (typeof value === 'function' || typeof value === 'symbol') throwDataClone()
    if (value === null || typeof value !== 'object') return value
    const existing = seen.get(value)
    if (existing !== undefined) return existing
    const transfer = transfers.entries.get(value)
    if (transfer !== undefined) return cloneTransferred(transfer, seen)
    return cloneContainer(value, seen, transfers)
  }

  const cloneTransferred = (transfer, seen) => {
    if (transfer.buffer) return cloneBuffer(transfer.value, seen)
    seen.set(transfer.value, transfer.prepared.clone)
    return transfer.prepared.clone
  }

  const cloneContainer = (value, seen, transfers) => {
    if (isNonCloneable(value)) throwDataClone()
    if (value instanceof Date) return new Date(value.getTime())
    if (value instanceof RegExp) return new RegExp(value.source, value.flags)
    if (value instanceof ArrayBuffer) return cloneBuffer(value, seen)
    if (value instanceof DataView) return cloneDataView(value, seen, transfers)
    if (ArrayBuffer.isView(value)) return cloneTypedArray(value, seen, transfers)
    if (value instanceof Map) return cloneMap(value, seen, transfers)
    if (value instanceof Set) return cloneSet(value, seen, transfers)
    if (value instanceof Error) return cloneError(value)
    if (Array.isArray(value)) return cloneArray(value, seen, transfers)
    return cloneObject(value, seen, transfers)
  }

  const isNonCloneable = (value) =>
    value instanceof Promise ||
    value instanceof WeakMap ||
    value instanceof WeakSet ||
    isPlatformObject(value, 'MessagePort') ||
    isPlatformObject(value, 'BroadcastChannel') ||
    NON_CLONEABLE.some((name) => isPlatformObject(value, name) || isDetachedPlatformObject(value, name))

  const isPlatformObject = (value, name) =>
    typeof globalThis[name] === 'function' && value instanceof globalThis[name]

  const isDetachedPlatformObject = (value, name) =>
    typeof globalThis[name] !== 'function' && value.constructor?.name === name

  const cloneBuffer = (buffer, seen) => {
    if (buffer.detached) throwDataClone()
    const options = buffer.resizable ? { maxByteLength: buffer.maxByteLength } : {}
    const clone = new ArrayBuffer(buffer.byteLength, options)
    new Uint8Array(clone).set(new Uint8Array(buffer))
    seen.set(buffer, clone)
    return clone
  }

  const cloneDataView = (view, seen, transfers) => {
    const clone = new DataView(cloneValue(view.buffer, seen, transfers), view.byteOffset, view.byteLength)
    seen.set(view, clone)
    return clone
  }

  const cloneTypedArray = (view, seen, transfers) => {
    const clone = new view.constructor(cloneValue(view.buffer, seen, transfers), view.byteOffset, view.length)
    seen.set(view, clone)
    return clone
  }

  const cloneMap = (value, seen, transfers) => {
    const clone = new Map()
    seen.set(value, clone)
    for (const [key, entry] of value) clone.set(cloneValue(key, seen, transfers), cloneValue(entry, seen, transfers))
    return clone
  }

  const cloneSet = (value, seen, transfers) => {
    const clone = new Set()
    seen.set(value, clone)
    for (const entry of value) clone.add(cloneValue(entry, seen, transfers))
    return clone
  }

  const cloneArray = (value, seen, transfers) => {
    const clone = new Array(value.length)
    seen.set(value, clone)
    for (let i = 0; i < value.length; i++) clone[i] = cloneValue(value[i], seen, transfers)
    return clone
  }

  const cloneObject = (value, seen, transfers) => {
    const clone = {}
    seen.set(value, clone)
    for (const key of Object.keys(value)) clone[key] = cloneValue(value[key], seen, transfers)
    return clone
  }

  const cloneError = (error) => {
    const clone = new error.constructor(error.message)
    clone.name = error.name
    if (error.stack) clone.stack = error.stack
    return clone
  }

  globalThis.structuredClone = structuredClone
  globalThis.__registerTransferable = registerTransferable
}
installStructuredClone(globalThis)
