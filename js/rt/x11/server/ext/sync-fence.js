// sync-fence — the xshmfence shared page (0 untriggered, 1 triggered, -1
// waiters) and the SYNC fence objects that use it.

import { free_resource } from 'rt:x11/server/resources.js'

const FENCE_BYTES = 8
const FENCE_PAGE = 4096
const PROT_READ = 1
const PROT_WRITE = 2
const MAP_SHARED = 1
const NOT_TRIGGERED = 'match'
const the_null = () => null
const the_error = (error) => error

const waits_of = (state) => state.syncFenceAwaits ?? (state.syncFenceAwaits = [])

const word_of = (bytes) =>
  bytes === null || bytes === undefined || bytes.length < 4
    ? null
    : new DataView(bytes.buffer, bytes.byteOffset, 4).getInt32(0, true)

export const fence_pointer = async (fence) => {
  if (fence === null || fence === undefined || fence.released === true) return null
  if (fence.pointer !== null && fence.pointer !== undefined) return fence.pointer
  if (fence.ready === null || fence.ready === undefined) return null
  return Promise.resolve(fence.ready).then((pointer) => pointer ?? null).catch(the_null)
}

export const fence_query = async (fence) => {
  if (fence === null || fence === undefined) return true
  const pointer = await fence_pointer(fence)
  const shim = fence.shim ?? null
  if (pointer === null || pointer === undefined || shim === null) return fence.triggered === true
  if (typeof shim.shmfence_query === 'function') {
    const queried = await Promise.resolve(shim.shmfence_query(pointer)).catch(the_null)
    if (queried !== null && queried !== undefined && !(queried instanceof Error)) return queried > 0
  }
  const bytes = await Promise.resolve(shim.read_bytes(pointer, FENCE_BYTES)).catch(the_null)
  return word_of(bytes) === 1
}

export const fence_trigger = async (fence) => {
  if (fence === null || fence === undefined) return null
  fence.triggered = true
  const pointer = await fence_pointer(fence)
  const shim = fence.shim ?? null
  if (pointer === null || pointer === undefined || shim === null) return null
  if (typeof shim.shmfence_trigger === 'function') {
    await Promise.resolve().then(() => shim.shmfence_trigger(pointer)).catch(the_error)
    return null
  }
  await Promise.resolve().then(() => shim.write_bytes(pointer, Uint8Array.of(1, 0, 0, 0))).catch(the_error)
  return null
}

export const fence_reset = async (fence) => {
  if (fence === null || fence === undefined) return null
  fence.triggered = false
  const pointer = await fence_pointer(fence)
  const shim = fence.shim ?? null
  if (pointer === null || pointer === undefined || shim === null) return null
  if (typeof shim.shmfence_reset === 'function') {
    await Promise.resolve().then(() => shim.shmfence_reset(pointer)).catch(the_error)
    return null
  }
  await Promise.resolve().then(() => shim.write_bytes(pointer, new Uint8Array(4))).catch(the_error)
  return null
}

const close_page_fd = (shim, fd) =>
  Promise.resolve().then(() => shim.close(fd)).catch(the_error)

const unmap_page = (shim, pointer) =>
  Promise.resolve().then(() => shim.munmap(pointer, FENCE_PAGE)).catch(the_error)

export const map_fence_page = async (fence, shim, fd, triggered) => {
  if (fence.released === true) {
    await close_page_fd(shim, fd)
    return null
  }
  const pointer = await Promise.resolve()
    .then(() => shim.mmap(FENCE_PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0))
    .catch(the_null)
  if (pointer === null || pointer === undefined) {
    await close_page_fd(shim, fd)
    return null
  }
  if (fence.released === true) {
    await unmap_page(shim, pointer)
    await close_page_fd(shim, fd)
    return null
  }
  fence.shim = shim
  fence.pointer = pointer
  fence.fd = fd
  if (triggered === true) await fence_trigger(fence)
  if (fence.released === true) return null
  return pointer
}

export const open_fence_page = async (fence, shim, triggered) => {
  if (shim === null || shim === undefined || fence.released === true) return null
  const fd = await Promise.resolve().then(() => shim.memfd_create('dominux-fence', FENCE_PAGE)).catch(the_error)
  if (fd instanceof Error || !(fd >= 0)) return null
  const pointer = await map_fence_page(fence, shim, fd, triggered)
  return pointer === null ? null : pointer
}

const release_page = async (shim, pointer, fd) => {
  if (pointer !== null) {
    await fence_trigger({ shim, pointer, triggered: false }).catch(the_error)
    await unmap_page(shim, pointer)
  }
  if (fd >= 0) await close_page_fd(shim, fd)
  return null
}

export const release_fence_page = (fence) => {
  if (fence === null || fence === undefined || fence.released === true) return null
  fence.released = true
  const pointer = fence.pointer ?? null
  const shim = fence.shim ?? null
  const fd = fence.fd ?? -1
  fence.pointer = null
  fence.shim = null
  fence.fd = -1
  if (shim === null) return null
  release_page(shim, pointer, fd).catch(the_error)
  return null
}

export const fence_page_bytes = FENCE_PAGE

const release_waits = (state, fence) => {
  state.syncFenceAwaits = waits_of(state).filter((wait) => !wait.fences.includes(fence))
  return null
}

const release_fence = (state, fence) => {
  fence.triggered = false
  release_fence_page(fence)
  return release_waits(state, fence)
}

export const create_fence = (state, client, id, drawable, triggered) => {
  if (state.resources.has(id)) return 'id'
  const fence = { type: 'fence', id, owner: client.id, drawable, triggered }
  fence.release = () => release_fence(state, fence)
  state.resources.set(id, fence)
  return null
}

export const destroy_fence = (state, fence) => {
  free_resource(state, fence.id)
  return null
}

export const reset_fence = (fence) => {
  if (fence.triggered !== true) return NOT_TRIGGERED
  fence_reset(fence).catch(the_error)
  return null
}

export const set_fence_triggered = (state, fence, triggered) => {
  if (triggered === true) {
    fence_trigger(fence).catch(the_error)
    release_waits(state, fence)
    return null
  }
  fence.triggered = false
  fence_reset(fence).catch(the_error)
  return null
}

export const query_fence = (fence) => fence_query(fence)

export const add_await_fence = (state, client, fences) => {
  if (fences.some((fence) => fence.triggered === true)) return null
  waits_of(state).push({ client, fences })
  return null
}
