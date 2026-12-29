// DRI3 1.3 — the render node handle, dma-buf pixmaps and their fences.

import { DRI3 } from 'rt:x11/server/protocol/dri3.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { import_pixmap } from 'rt:x11/server/pictures.js'
import { client_owns, free_resource } from 'rt:x11/server/resources.js'
import { isPointer, pointerHandle } from 'rt:ffi'
import { close_fd, close_fds, shim_or_null } from '../fds.js'
import { with_pin } from './pin.js'
import {
  map_fence_page,
  open_fence_page,
  release_fence_page,
} from './sync-fence.js'

const SERVER_MAJOR = 1
const SERVER_MINOR = 3
const PROT_READ = 1
const MAP_SHARED = 1
const O_RDONLY = 0
const O_CLOEXEC = 0x80000
const POLLIN = 1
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
      case DRI3.Open: return open(ctx, r)
      case DRI3.PixmapFromBuffer: return pixmap_from_buffer(ctx, r)
      case DRI3.BufferFromPixmap: return buffer_from_pixmap(ctx, r)
      case DRI3.FenceFromFD: return fence_from_fd(ctx, r)
      case DRI3.FDFromFence: return fd_from_fence(ctx, r)
      case DRI3.GetSupportedModifiers: return supported_modifiers(ctx, r)
      case DRI3.PixmapFromBuffers: return pixmap_from_buffers(ctx, r)
      case DRI3.BuffersFromPixmap: return buffers_from_pixmap(ctx, r)
      case DRI3.SetDRMDeviceInUse: return set_drm_device(ctx, r)
      case DRI3.ImportSyncobj: return import_syncobj(ctx, r)
      case DRI3.FreeSyncobj: return free_syncobj(ctx, r)
      default: return ctx.bad()
    }
  },
}

const defer = (task) => Promise.resolve().then(task).catch(the_error)

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const minor = client_major === SERVER_MAJOR ? Math.min(client_minor, SERVER_MINOR) : SERVER_MINOR
  return ctx.reply(0, (w) => { w.u32(SERVER_MAJOR); w.u32(minor) })
}

const card_render_node = (card) => {
  const match = /^\/dev\/dri\/card(\d+)$/.exec(String(card ?? ''))
  return match === null ? null : `/dev/dri/renderD${128 + Number(match[1])}`
}

const primary_card = (state) => {
  const backend = state.backend, heads = Array.isArray(backend?.heads) ? backend.heads : []
  const head = heads.find((entry) => entry.primary === true) ?? heads[0]
  if (typeof head?.cardPath === 'string') return head.cardPath
  const card = state.config?.card
  if (typeof card === 'string' && card !== '') return card
  const cards = state.config?.cards
  if (Array.isArray(cards) && typeof cards[0] === 'string') return cards[0]
  return Number.isInteger(backend?.primaryCardIndex) ? `/dev/dri/card${backend.primaryCardIndex}` : null
}

const render_node_paths = (state) => {
  const configured = typeof state.config?.renderNode === 'string' && state.config.renderNode !== ''
    ? state.config.renderNode
    : null
  const derived = card_render_node(primary_card(state))
  return [...new Set([configured, derived, ...RENDER_NODES].filter((path) => path !== null))]
}

const open_render_node = async (state) => {
  const shim = await shim_or_null(state)
  if (shim === null) return -1
  for (const path of render_node_paths(state)) {
    const fd = await shim.open_card(path).catch(the_minus_one)
    if (fd >= 0) return fd
  }
  return -1
}

const open = (ctx, r) => {
  const drawable = r.u32()
  r.u32()
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(ERROR.Drawable, drawable)
  defer(async () => {
    const fd = await open_render_node(ctx.state)
    if (fd < 0) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, 0))
    if (ctx.client.closed === true) return close_fd(ctx.state, fd)
    return ctx.reply_fd(1, fd, () => {})
  })
  return null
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
  if (count !== 1 || needs_aux_planes(modifier)) {
    close_fds(ctx.state, fds)
    return ctx.error(ERROR.Value, count)
  }
  return import_buffer(ctx, {
    pixmap, drawable, width, height, stride, depth, bpp, strides, offsets, modifier,
    fd: fds[0] ?? -1,
  }, fds)
}

const reopen = async (state, fd) => {
  if (!(fd >= 0)) return -1
  const shim = await shim_or_null(state)
  if (shim === null) return -1
  return shim.dup(fd).catch(the_minus_one)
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
    if (!(fd >= 0)) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, id))
    if (ctx.client.closed === true) return close_fd(ctx.state, fd)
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
    if (!(fd >= 0)) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, id))
    if (ctx.client.closed === true) return close_fd(ctx.state, fd)
    const modifier = pixmap.modifier ?? 0n
    return ctx.reply_fd(1, fd, (w) => {
      w.u16(pixmap.width).u16(pixmap.height).pad(4)
      w.u32(Number(modifier & 0xffffffffn)).u32(Number((modifier >> 32n) & 0xffffffffn))
      w.u8(pixmap.depth ?? 24).u8(pixmap.bpp ?? 32).pad(6)
    })
  })
  return null
}

const fence_from_fd = (ctx, r) => {
  const drawable = r.u32()
  const fence = r.u32()
  const triggered = r.u8() !== 0
  r.pad(3)
  const state = ctx.state
  const fds = claim_fds(ctx, 1)
  const fd = fds[0] ?? -1
  if (ctx.client.closed === true) {
    close_fds(state, fds)
    return null
  }
  if (ctx.res(drawable, 'drawable') === null) {
    close_fds(state, fds)
    return ctx.error(ERROR.Drawable, drawable)
  }
  if (state.resources.has(fence)) {
    close_fds(state, fds)
    return ctx.error(ERROR.IDChoice, fence)
  }
  const record = { type: 'fence', id: fence, owner: ctx.client.id, drawable, triggered }
  record.release = () => release_fence_page(record)
  state.resources.set(fence, record)
  if (fd >= 0) {
    record.ready = (async () => {
      if (record.released === true) return close_fd(state, fd)
      const shim = await shim_or_null(state)
      if (shim === null) return close_fd(state, fd)
      const pointer = await map_fence_page(record, shim, fd, triggered)
      if (pointer === null) record.fd = -1
      return pointer
    })()
  }
  return null
}

const fd_from_fence = (ctx, r) => {
  const drawable = r.u32()
  const fence = r.u32()
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(ERROR.Drawable, drawable)
  const record = ctx.res(fence, 'fence')
  if (record === null) return ctx.error(ERROR.IDChoice, fence)
  defer(async () => {
    if (record.released === true) return ctx.client.out.push(ctx.error(ERROR.Implementation, fence))
    const shim = record.shim ?? await shim_or_null(ctx.state)
    if (shim === null) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, fence))
    if (record.fd === undefined || record.fd < 0) {
      const pointer = await open_fence_page(record, shim, record.triggered === true)
      if (pointer === null) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, fence))
    }
    if (ctx.client.closed === true || record.released === true) {
      return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, fence))
    }
    const fd = await shim.dup(record.fd).catch(the_minus_one)
    if (!(fd >= 0)) return ctx.client.closed === true ? null : ctx.client.out.push(ctx.error(ERROR.Implementation, fence))
    if (ctx.client.closed === true || record.released === true) return close_fd(ctx.state, fd)
    return ctx.reply_fd(1, fd, () => {})
  })
  return null
}

// A single-fd pixmap cannot carry the extra buffers or metadata of a compressed
// modifier: AMD DCC and Intel CCS layouts must not be advertised.
const INTEL_VENDOR = 0x01n
const AMD_VENDOR = 0x02n
const AMD_DCC_SHIFT = 13n
const INTEL_FORMAT_MOD_MASK = 0x00ffffffffffffffn
const INVALID_MODIFIER = 0xffffffffffffffffn
const INTEL_CCS_MODIFIERS = new Set([
  4n, 5n, 6n, 7n, 8n, 10n, 11n, 12n, 13n, 14n, 15n, 16n, 17n,
])
const needs_aux_planes = (modifier) => {
  if (modifier === INVALID_MODIFIER) return true
  const vendor = (modifier >> 56n) & 0xffn
  if (vendor === INTEL_VENDOR) return INTEL_CCS_MODIFIERS.has(modifier & INTEL_FORMAT_MOD_MASK)
  return vendor === AMD_VENDOR && ((modifier >> AMD_DCC_SHIFT) & 1n) === 1n
}

const importable = (modifiers) => {
  const unique = [...new Set(modifiers.map((modifier) => BigInt(modifier)))]
  const single = unique.filter((modifier) => !needs_aux_planes(modifier))
  return single.length > 0 || unique.length === 0 ? single : [0n]
}

const modifiers_of = (state, request) => {
  const hook = state.hooks?.ext?.dri3?.modifiers
  return typeof hook === 'function' ? importable(hook(state, request)) : []
}

const write_modifiers = (w, modifiers) => {
  for (const modifier of modifiers) {
    w.u32(Number(modifier & 0xffffffffn))
    w.u32(Number((modifier >> 32n) & 0xffffffffn))
  }
}

const supported_modifiers = (ctx, r) => {
  const window = r.u32()
  const depth = r.u8()
  const bpp = r.u8()
  r.pad(2)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  if (bpp !== 32 || (depth !== 24 && depth !== 32)) return ctx.error(ERROR.Match, 0)
  const modifiers = modifiers_of(ctx.state, { window, depth, bpp })
  return ctx.reply(0, (w) => {
    w.u32(modifiers.length).u32(modifiers.length).pad(16)
    write_modifiers(w, modifiers)
    write_modifiers(w, modifiers)
  })
}

const set_drm_device = (ctx, r) => {
  const windowId = r.u32()
  const major = r.u32()
  const minor = r.u32()
  const window = ctx.res(windowId, 'window')
  if (window === null) return ctx.error(ERROR.Window, windowId)
  window.drmDevice = { major, minor }
  return null
}

const import_syncobj = (ctx, r) => {
  const id = r.u32()
  const drawable = r.u32()
  const fds = claim_fds(ctx, 1)
  const fd = fds[0] ?? -1
  if (ctx.res(drawable, 'drawable') === null) {
    close_fds(ctx.state, fds)
    return ctx.error(ERROR.Drawable, drawable)
  }
  if (!client_owns(ctx.client, id) || ctx.state.resources.has(id)) {
    close_fds(ctx.state, fds)
    return ctx.error(ERROR.IDChoice, id)
  }
  if (!(fd >= 0)) return ctx.error(ERROR.Value, id)
  const record = { type: 'syncobj', id, owner: ctx.client.id, drawable, fd }
  record.release = () => {
    const closing = record.fd
    record.fd = -1
    close_fd(ctx.state, closing)
  }
  ctx.state.resources.set(id, record)
  return null
}

const free_syncobj = (ctx, r) => {
  const id = r.u32()
  const record = ctx.state.resources.get(id) ?? null
  if (record === null || record.type !== 'syncobj') return ctx.error(ERROR.Value, id)
  free_resource(ctx.state, id)
  return null
}
