// DRI3 1.4 — the render node handle, dma-buf pixmaps and their fences.

import { DRI3 } from 'rt:x11/server/protocol/dri3.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { import_pixmap } from 'rt:x11/server/pictures.js'
import { client_owns } from 'rt:x11/server/resources.js'
import { isPointer, pointerHandle } from 'rt:ffi'
import { with_pin } from './pin.js'

const SERVER_MAJOR = 1
const SERVER_MINOR = 4
const PAGE = 4096
const PROT_READ = 1
const PROT_WRITE = 2
const MAP_SHARED = 1
const O_RDONLY = 0
const O_CLOEXEC = 0x80000
const POLLIN = 1
const FENCE_BYTES = 8
const PLANE_SLOTS = 4
const RENDER_NODES = ['/dev/dri/renderD128', '/dev/dri/renderD129', '/dev/dri/renderD130', '/dev/dri/renderD131']
const the_null = () => null
const the_error = (error) => error
const the_minus_one = () => -1
const is_null = (value) => !isPointer(value) || pointerHandle(value) === 0
const NO_DRI3 = Object.freeze({
  load_shim: () => Promise.resolve(null),
  read_gpu: () => Promise.resolve(null),
  free_gpu: () => null,
})

const dri3_hooks = (state) => state.hooks.ext?.dri3 ?? NO_DRI3

export const extension = {
  name: 'DRI3',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case DRI3.QueryVersion: return query_version(ctx, r)
      case DRI3.Open: return open(ctx)
      case DRI3.PixmapFromBuffer: return pixmap_from_buffer(ctx, r)
      case DRI3.BufferFromPixmap: return buffer_from_pixmap(ctx, r)
      case DRI3.FenceFromFD: return fence_from_fd(ctx, r)
      case DRI3.FDFromFence: return fd_from_fence(ctx, r)
      case DRI3.GetSupportedModifiers: return supported_modifiers(ctx, r)
      case DRI3.PixmapFromBuffers: return pixmap_from_buffers(ctx, r)
      case DRI3.BuffersFromPixmap: return buffers_from_pixmap(ctx, r)
      case DRI3.SetDRMDeviceInUse: return set_drm_device(ctx, r)
      default: return ctx.bad()
    }
  },
}

const shim_of = (state) =>
  state.dri3Shim ?? (state.dri3Shim = Promise.resolve().then(() => dri3_hooks(state).load_shim(state)))

const shim_or_null = (state) => shim_of(state).catch(the_null)

const defer = (task) => Promise.resolve().then(task).catch(the_error)

const with_shim = (state, task) =>
  defer(async () => {
    const shim = await shim_or_null(state)
    return shim === null ? null : task(shim)
  })

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const minor = client_major === SERVER_MAJOR ? Math.min(client_minor, SERVER_MINOR) : SERVER_MINOR
  return ctx.reply(0, (w) => { w.u32(SERVER_MAJOR); w.u32(minor) })
}

const open_render_node = async (state) => {
  const shim = await shim_or_null(state)
  if (shim === null) return -1
  const preferred = state.config?.renderNode
  const paths = preferred === undefined ? RENDER_NODES : [preferred, ...RENDER_NODES]
  for (const path of paths) {
    const fd = await shim.open_card(path).catch(the_minus_one)
    if (fd >= 0) return fd
  }
  return -1
}

const open = (ctx) => {
  defer(async () => {
    const fd = await open_render_node(ctx.state)
    if (fd < 0) return ctx.client.out.push(ctx.error(ERROR.Implementation, 0))
    return ctx.reply_fd(1, fd, () => {})
  })
  return null
}

const close_fds = (state, fds) => {
  if (fds.length === 0) return
  with_shim(state, async (shim) => {
    for (const fd of fds) await shim.close(fd).catch(the_error)
    return null
  })
}

// One recvmsg can carry the fds of several requests, and the connection hands
// the whole batch to the first fd-bearing request. Return the surplus to the
// client queue so the requests that follow still receive their descriptors.
const claim_fds = (ctx, count) => {
  const fds = ctx.req.fds ?? []
  const mine = fds.slice(0, count)
  if (fds.length > count) ctx.client.fds.unshift(...fds.slice(count))
  return mine
}

const adopt = (state, record) => {
  record.read = () => read_pixmap(state, record)
  record.release = () => release_pixmap(state, record)
  return record
}

const fd_matches = async (shim, fd, expected) => {
  if (!(fd >= 0)) return false
  const size = await shim.fd_size(fd).catch(the_minus_one)
  return size > 0 && (expected === undefined || size === expected)
}

// The close is deferred until the shim is ready, so the descriptor number may
// already belong to a freshly accepted client socket. Clearing it here and
// checking its size before closing keeps that socket out of reach.
const release_pixmap = (state, record) => {
  const fd = record.fd
  const expected = record.fdSize
  record.fd = -1
  record.released = true
  const finish = () => {
    dri3_hooks(state).free_gpu(state, record)
    with_shim(state, async (shim) => {
      if (record.dma !== undefined) await shim.munmap(record.dma.pointer, record.dma.span).catch(the_error)
      record.dma = undefined
      if (await fd_matches(shim, fd, expected)) await shim.close(fd).catch(the_error)
      return null
    })
  }
  if ((record.pins ?? 0) > 0) {
    record.releaseWhenFree = finish
    return
  }
  finish()
}

const poll_ready = async (shim, fd) => {
  const block = await shim.alloc(8).catch(the_null)
  if (block === null) return null
  const bytes = new Uint8Array(8)
  const view = new DataView(bytes.buffer)
  view.setInt32(0, fd, true)
  view.setInt16(4, POLLIN, true)
  await shim.write_bytes(block, bytes).catch(the_error)
  await shim.poll(block, 1, 8).catch(the_error)
  await shim.free(block).catch(the_error)
  return null
}

const map_pixmap = async (shim, fd, length) => {
  await poll_ready(shim, fd)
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

const check = (ctx, spec) => {
  if (!client_owns(ctx.client, spec.pixmap) || ctx.state.resources.has(spec.pixmap)) {
    return ctx.error(ERROR.IDChoice, spec.pixmap)
  }
  if (ctx.res(spec.drawable, 'drawable') === null) return ctx.error(ERROR.Drawable, spec.drawable)
  if (!(spec.width > 0) || !(spec.height > 0)) return ctx.error(ERROR.Value, spec.pixmap)
  if (spec.depth !== 24 && spec.depth !== 32) return ctx.error(ERROR.Match, 0)
  if (spec.bpp !== 32) return ctx.error(ERROR.Match, 0)
  if (!(spec.fd >= 0)) return ctx.error(ERROR.Implementation, 0)
  if (spec.stride < spec.width * 4) return ctx.error(ERROR.Alloc, spec.stride)
  if (spec.size !== undefined && spec.size > 0 && spec.size < spec.stride * spec.height) {
    return ctx.error(ERROR.Alloc, spec.size)
  }
  return null
}

const import_buffer = (ctx, spec, fds) => {
  const failure = check(ctx, spec)
  if (failure !== null) {
    close_fds(ctx.state, fds)
    return failure
  }
  const record = import_pixmap(ctx.state, ctx.client, spec.pixmap, spec)
  const stride = spec.stride > 0 ? spec.stride : spec.width * 4
  record.fdSize = spec.size > 0 ? spec.size : stride * spec.height
  adopt(ctx.state, record)
  close_fds(ctx.state, fds.slice(1))
  return null
}

const pixmap_from_buffer = (ctx, r) => {
  const pixmap = r.u32()
  const drawable = r.u32()
  const size = r.u32()
  const width = r.u16()
  const height = r.u16()
  const stride = r.u16()
  const depth = r.u8()
  const bpp = r.u8()
  const fds = claim_fds(ctx, 1)
  return import_buffer(ctx, {
    pixmap, drawable, size, width, height, stride, depth, bpp,
    strides: [stride], offsets: [0], fd: fds[0] ?? -1,
  }, fds)
}

const pixmap_from_buffers = (ctx, r) => {
  const pixmap = r.u32()
  const drawable = r.u32()
  const count = r.u8()
  r.pad(3)
  const width = r.u16()
  const height = r.u16()
  const strides = []
  const offsets = []
  for (let index = 0; index < PLANE_SLOTS; index++) {
    strides.push(r.u32())
    offsets.push(r.u32())
  }
  const depth = r.u8()
  const bpp = r.u8()
  r.pad(2)
  const modifier = BigInt(r.u32()) | (BigInt(r.u32()) << 32n)
  const stride = strides[0] ?? 0
  const fds = claim_fds(ctx, Math.max(count, 1))
  return import_buffer(ctx, {
    pixmap, drawable, width, height, stride, depth, bpp, strides, offsets, modifier,
    fd: fds[0] ?? -1,
  }, fds)
}

const reopen = async (state, fd) => {
  if (!(fd >= 0)) return -1
  const shim = await shim_or_null(state)
  if (shim === null) return -1
  return shim.open(`/proc/self/fd/${fd}`, O_RDONLY | O_CLOEXEC, 0).catch(the_minus_one)
}

const geometry = (pixmap) => {
  const stride = pixmap.stride > 0 ? pixmap.stride : pixmap.width * 4
  return { stride, size: stride * pixmap.height }
}

const buffer_from_pixmap = (ctx, r) => {
  const id = r.u32()
  const pixmap = ctx.res(id, 'pixmap')
  if (pixmap === null) return ctx.error(ERROR.Pixmap, id)
  defer(async () => {
    const fd = await reopen(ctx.state, pixmap.fd ?? -1)
    if (fd < 0) return ctx.client.out.push(ctx.error(ERROR.Implementation, id))
    const { stride, size } = geometry(pixmap)
    return ctx.reply_fd(1, fd, (w) => {
      w.u32(size)
      w.u16(pixmap.width).u16(pixmap.height).u16(stride)
      w.u8(pixmap.depth ?? 24).u8(pixmap.bpp ?? 32).pad(12)
    })
  })
  return null
}

const buffers_from_pixmap = (ctx, r) => {
  const id = r.u32()
  const pixmap = ctx.res(id, 'pixmap')
  if (pixmap === null) return ctx.error(ERROR.Pixmap, id)
  defer(async () => {
    const fd = await reopen(ctx.state, pixmap.fd ?? -1)
    if (fd < 0) return ctx.client.out.push(ctx.error(ERROR.Implementation, id))
    const { stride } = geometry(pixmap)
    return ctx.reply_fd(1, fd, (w) => {
      w.u16(pixmap.width).u16(pixmap.height).pad(4)
      w.u32(0).u32(0)
      w.u8(pixmap.depth ?? 24).u8(pixmap.bpp ?? 32).pad(6)
      w.u32(stride).u32(pixmap.offsets?.[0] ?? 0)
    })
  })
  return null
}

const value_of = (bytes) =>
  bytes === null || bytes === undefined || bytes.length < FENCE_BYTES
    ? null
    : new DataView(bytes.buffer, bytes.byteOffset, FENCE_BYTES).getBigUint64(0, true)

const read_fence_value = (shim, pointer) => {
  if (pointer === null || pointer === undefined) return Promise.resolve(null)
  if (shim === null || shim === undefined || typeof shim.read_bytes !== 'function') return Promise.resolve(null)
  return Promise.resolve(shim.read_bytes(pointer, FENCE_BYTES)).then(value_of).catch(the_null)
}

const map_fence = async (state, record, fd) => {
  const shim = await shim_or_null(state)
  if (shim === null) return null
  const pointer = await shim.mmap(PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0).catch(the_null)
  await shim.close(fd).catch(the_error)
  if (pointer === null) return null
  record.shim = shim
  record.pointer = pointer
  record.fenceValue = await read_fence_value(shim, pointer)
  return pointer
}

const fence_from_fd = (ctx, r) => {
  const drawable = r.u32()
  const fence = r.u32()
  const triggered = r.u8() !== 0
  r.pad(3)
  const state = ctx.state
  const fds = claim_fds(ctx, 1)
  const fd = fds[0] ?? -1
  if (ctx.res(drawable, 'drawable') === null) {
    close_fds(state, fds)
    return ctx.error(ERROR.Drawable, drawable)
  }
  if (state.resources.has(fence)) {
    close_fds(state, fds)
    return ctx.error(ERROR.IDChoice, fence)
  }
  const record = { type: 'fence', id: fence, owner: ctx.client.id, drawable, triggered }
  state.resources.set(fence, record)
  if (fd >= 0) record.ready = map_fence(state, record, fd)
  return null
}

const fd_from_fence = (ctx, r) => {
  r.u32()
  r.u32()
  return ctx.error(ERROR.Implementation, 0)
}

const modifiers_of = (state) => {
  const hook = state.hooks?.ext?.dri3?.modifiers
  return typeof hook === 'function' ? hook(state) : []
}

const write_modifiers = (w, modifiers) => {
  w.u32(modifiers.length)
  for (const modifier of modifiers) {
    w.u32(Number(modifier & 0xffffffffn))
    w.u32(Number((modifier >> 32n) & 0xffffffffn))
  }
}

const supported_modifiers = (ctx, r) => {
  r.u32()
  r.u32()
  r.u8()
  r.pad(3)
  const modifiers = modifiers_of(ctx.state)
  return ctx.reply(0, (w) => {
    write_modifiers(w, modifiers)
    write_modifiers(w, modifiers)
  })
}

const set_drm_device = (ctx, r) => {
  r.u32()
  r.u32()
  return null
}
