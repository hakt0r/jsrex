import { isPointer, pointerHandle } from 'rt:ffi'
import { waitAny } from 'rt:os'
import { close_fd, shim_or_null } from '../fds.js'
import { with_pin } from './pin.js'

const PROT_READ = 1
const MAP_SHARED = 1
const POLLIN = 1
const the_null = () => null
const the_error = (error) => error
const is_null = (value) => !isPointer(value) || pointerHandle(value) === 0
const defer = (task) => Promise.resolve().then(task).catch(the_error)
const NO_DRI3 = Object.freeze({
  load_shim: () => Promise.resolve(null),
  read_gpu: () => Promise.resolve(null),
  free_gpu: () => null,
})

const dri3_hooks = (state) => state.hooks.ext?.dri3 ?? NO_DRI3

export const adopt = (state, record) => {
  record.read = () => read_pixmap(state, record)
  record.release = () => release_pixmap(state, record)
  return record
}

const release_pixmap = (state, record) => {
  if (record.released === true) return
  const fd = record.fd
  const dma = record.dma
  record.fd = -1
  record.dma = undefined
  record.released = true
  const finish = () => {
    dri3_hooks(state).free_gpu(state, record)
    defer(async () => {
      const shim = await shim_or_null(state)
      if (dma !== undefined && dma !== null && shim !== null) {
        await Promise.resolve().then(() => shim.munmap(dma.pointer, dma.span)).catch(the_error)
      }
      await close_fd(state, fd)
      return null
    })
  }
  if ((record.pins ?? 0) > 0) {
    record.releaseWhenFree = finish
    return
  }
  finish()
}

const poll_ready = async (fd) => {
  const ready = await Promise.resolve()
    .then(() => waitAny([{ fd, events: POLLIN }], { timeout: 8 }))
    .catch(the_error)
  return ready instanceof Error ? null : ready
}

const map_pixmap = async (shim, fd, length) => {
  await poll_ready(fd)
  const direct = await shim.mmap(length, PROT_READ, MAP_SHARED, fd, 0).catch(the_null)
  return direct === null ? null : { pointer: direct, span: length }
}

// radv exports swapchain images with AMDGPU_GEM_CREATE_NO_CPU_ACCESS, so the
// descriptor refuses every mmap. The consumer reads those bytes through its own
// GPU device instead; the engine only asks.
const read_empty = () => Promise.resolve(null)

const read_gpu = (state, record, fd) =>
  (dri3_hooks(state).read_gpu ?? read_empty)(state, record, fd)

const read_pixmap_body = async (state, record) => {
  const fd = record.fd
  if (!(fd >= 0)) return null
  if ((record.modifier ?? 0n) !== 0n) return read_gpu(state, record, fd)
  const shim = await shim_or_null(state)
  if (shim === null) return null
  const stride = record.stride > 0 ? record.stride : record.width * 4
  const offset = record.offsets?.[0] ?? 0
  const length = stride * record.height
  if (!(length > 0)) return null
  if (record.dma === undefined) record.dma = await map_pixmap(shim, fd, offset + length)
  if (record.dma !== null && record.dma !== undefined) {
    const at = await shim.ptr_offset(record.dma.pointer, offset)
    const bytes = is_null(at) ? null : await shim.read_bytes(at, length).catch(the_error)
    if (bytes !== null && !(bytes instanceof Error)) return { bytes, stride }
  }
  return read_gpu(state, record, fd)
}

const read_pixmap = (state, record) => with_pin(record, () => read_pixmap_body(state, record))
