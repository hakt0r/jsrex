// MIT-SHM 1.2 — shared-memory segments and their drawable operations.
import { MIT_SHM, MIT_SHM_ERROR, completion_event } from 'rt:x11/server/protocol/mitshm.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { add_resource, client_owns, free_resource } from 'rt:x11/server/resources.js'
import { isPointer, pointerHandle, readMemory, writeMemory } from 'rt:ffi'
import { bitmap_of } from 'rt:x11/server/bitmap.js'
import { mark_damage } from 'rt:x11/server/damage.js'
const SHM_READ_WRITE = 0
const PROT_READ = 1, PROT_WRITE = 2, MAP_SHARED = 1, BPP = 4, XYBITMAP = 1, ZPIXMAP = 2
const the_null = () => null, the_error = (error) => error, the_minus_one = () => -1
const NO_SHM = Object.freeze({ load: () => Promise.resolve(null) })
const shm_hooks = (state) => state.hooks.ext?.shm ?? NO_SHM
const render_of = (state) => state.hooks.render
const drawables_of = (state) => state.hooks.drawables
export const extension = {
  name: 'MIT-SHM',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case MIT_SHM.QueryVersion: return query_version(ctx, r)
      case MIT_SHM.Attach: return attach(ctx, r)
      case MIT_SHM.Detach: return detach(ctx, r)
      case MIT_SHM.PutImage: return put_image(ctx, r)
      case MIT_SHM.GetImage: return get_image(ctx, r)
      case MIT_SHM.CreatePixmap: return create_pixmap(ctx, r)
      case MIT_SHM.AttachFd: return attach_fd(ctx, r)
      case MIT_SHM.CreateSegment: return create_segment(ctx, r)
      default: return ctx.bad()
    }
  },
}
const bad_seg_code = (ctx) => (ctx.extension?.firstError ?? 0) + MIT_SHM_ERROR.BadSeg
const bad_seg = (ctx, value) => ctx.error(bad_seg_code(ctx), value)
const push_error = (ctx, code, value) => (ctx.client.out.push(ctx.error(code, value)), null)
const reject = (ctx, value) => push_error(ctx, bad_seg_code(ctx), value)
const query_version = (ctx) => {
  const [major, minor] = ctx.extension.version
  return ctx.reply(1, (w) => w.u16(major).u16(minor).u16(0).u16(0).u8(2).pad(15))
}
const shim_of = (state) =>
  state.shmShim ?? (state.shmShim = Promise.resolve().then(() => shm_hooks(state).load(state)))
const shim_or_null = (state) => shim_of(state).catch(the_null)
const live_pointer = (pointer) => isPointer(pointer) && pointerHandle(pointer) !== 0
const ptr_at = async (state, pointer, offset) => {
  const at = await shim_or_null(state).then((shim) => shim?.ptr_offset(pointer, offset)).catch(the_null)
  return live_pointer(at) ? at : null
}
const mapping_for = (state, client, shmid) => {
  const table = client.shmMappings ?? (client.shmMappings = new Map())
  const mapping = table.get(shmid) ?? { kind: 'sysv', shmid, size: 0, pointer: null, attaches: 0, refs: 0, errorSent: false }
  if (table.has(shmid)) return mapping
  table.set(shmid, mapping)
  mapping.promise = map_sysv(state, mapping)
  return mapping
}
const map_sysv = async (state, mapping) => {
  const shim = await shim_or_null(state)
  if (shim === null) return null
  const size = await shim.shm_size(mapping.shmid).catch(the_minus_one)
  const pointer = size > 0 ? await shim.shmat_flags(mapping.shmid, SHM_READ_WRITE).catch(the_null) : null
  if (!live_pointer(pointer)) return null
  mapping.size = size, mapping.pointer = pointer
  if (mapping.attaches === 0 && mapping.refs === 0) try_unmap(state, mapping)
  return pointer
}
const forget_mapping = (client, mapping) => {
  const table = client.shmMappings
  if (mapping.kind === 'sysv' && table !== undefined && table.get(mapping.shmid) === mapping) table.delete(mapping.shmid)
}
const try_unmap = (state, mapping) => {
  if (mapping.attaches > 0 || mapping.refs > 0 || mapping.pointer === null) return
  const pointer = mapping.pointer
  mapping.pointer = null
  shim_or_null(state).then((shim) =>
    shim === null ? null : mapping.kind === 'mmap' ? shim.munmap(pointer, mapping.size) : shim.shmdt(pointer),
  ).catch(the_null)
}
const mapping_pointer = async (state, mapping) =>
  mapping.pointer !== null || mapping.promise === undefined ? mapping.pointer : mapping.promise.catch(the_null)
const watch_mapping = (ctx, record) => {
  record.mapping.promise.then((pointer) => {
    if (pointer !== null || record.mapping.errorSent) return null
    record.mapping.errorSent = true
    if (ctx.state.resources.get(record.id) === record) free_resource(ctx.state, record.id)
    return reject(ctx, record.id)
  }).catch(the_error)
}
const add_segment = (ctx, shmseg, mapping, readOnly) => {
  const release = () => {
    mapping.attaches = Math.max(0, mapping.attaches - 1)
    forget_mapping(ctx.client, mapping)
    try_unmap(ctx.state, mapping)
  }
  const record = { type: 'segment', id: shmseg, kind: mapping.kind, mapping, readOnly, release }
  add_resource(ctx.state, ctx.client, shmseg, record)
  mapping.attaches += 1
  watch_mapping(ctx, record)
  return record
}
const release_drawable = (state, drawable, mapping) => {
  if (mapping === undefined || drawable.shmMapping !== mapping) return
  drawable.shmMapping = undefined
  mapping.refs = Math.max(0, mapping.refs - 1)
  try_unmap(state, mapping)
}
const bind_segment = (state, drawable, mapping) => {
  if (drawable.shmMapping === mapping) return
  release_drawable(state, drawable, drawable.shmMapping)
  drawable.shmMapping = mapping
  mapping.refs += 1
  drawable.release = () => release_drawable(state, drawable, mapping)
}
const attach = (ctx, r) => {
  const shmseg = r.u32(), shmid = r.u32()
  const readOnly = r.u8() !== 0
  r.skip(3)
  if (!client_owns(ctx.client, shmseg)) return ctx.error(ERROR.Value, shmseg)
  if (ctx.state.resources.has(shmseg)) return ctx.error(ERROR.Access, shmseg)
  add_segment(ctx, shmseg, mapping_for(ctx.state, ctx.client, shmid), readOnly)
  return null
}
const detach = (ctx, r) => {
  const shmseg = r.u32()
  if (ctx.res(shmseg, 'segment') === null) return bad_seg(ctx, shmseg)
  free_resource(ctx.state, shmseg)
  return null
}
const bitmap_line = (width) => Math.ceil(width / 32) * 4
const bit_set = (row, x) => (row[x >> 3] & (0x80 >> (x & 7))) !== 0

const shade_bits = (record, source, request) => {
  const bits = bitmap_of(record)
  if (bits === null) return
  for (let row = 0; row < request.height; row++) {
    const line = source.subarray(row * request.stride)
    for (let column = 0; column < request.width; column++) {
      const x = request.x + column, y = request.y + row
      if (x < 0 || x >= record.width || y < 0 || y >= record.height) continue
      bits[y * record.width + x] = bit_set(line, (request.bitOffset ?? 0) + column) ? 1 : 0
    }
  }
}

const unpack_bits = (source, request) => {
  const out = new Uint8Array(request.width * request.height * BPP)
  for (let row = 0; row < request.height; row++) {
    const line = source.subarray(row * request.stride)
    for (let column = 0; column < request.width; column++) {
      if (!bit_set(line, (request.bitOffset ?? 0) + column)) continue
      out.fill(0xff, (row * request.width + column) * BPP, (row * request.width + column + 1) * BPP)
    }
  }
  return out
}

// Both in-tree renderers accept only Uint8Array uploads, so this path copies the
// source rect once. A renderer advertising `external_uploads` receives the mapped
// pointer, offset and stride, letting the Vulkan path stage straight from the segment.
const queue_upload = async (state, renderer, image, request, pointer) => {
  const base = { kind: 'upload', image, x: request.x, y: request.y, width: request.width, height: request.height, stride: request.stride }
  if (renderer.external_uploads === true && request.bitmap !== true) {
    renderer.queue({ ...base, ptr: pointer, offset: request.byteOffset, length: request.length })
    return
  }
  const at = await ptr_at(state, pointer, request.byteOffset)
  if (at === null) return
  const bytes = await readMemory(at, request.length).catch(the_error)
  if (bytes instanceof Error) return
  if (request.bitmap !== true) {
    renderer.queue({ ...base, bytes })
    return
  }
  shade_bits(request.target, bytes, request)
  renderer.queue({ ...base, stride: request.width * BPP, bytes: unpack_bits(bytes, request) })
}
const put_image = (ctx, r) => {
  const drawable = r.u32()
  r.u32()
  const totalWidth = r.u16(), totalHeight = r.u16()
  const srcX = r.u16(), srcY = r.u16(), srcWidth = r.u16(), srcHeight = r.u16()
  const dstX = r.i16(), dstY = r.i16()
  const depth = r.u8(), format = r.u8(), sendEvent = r.u8() !== 0
  r.skip(1)
  const shmseg = r.u32(), offset = r.u32()
  const target = ctx.res(drawable, 'drawable')
  if (target === null) return ctx.error(ERROR.Drawable, drawable)
  const record = ctx.res(shmseg, 'segment')
  if (record === null) return bad_seg(ctx, shmseg)
  if (format !== ZPIXMAP || depth !== target.depth) return ctx.error(ERROR.Match, 0)
  if (srcWidth === 0 || srcHeight === 0 || srcX + srcWidth > totalWidth || srcY + srcHeight > totalHeight)
    return ctx.error(ERROR.Value, 0)
  const bitmap = target.depth === 1
  const bitOffset = bitmap ? srcX & 7 : 0
  const stride = bitmap ? bitmap_line(totalWidth) : totalWidth * BPP
  const byteOffset = bitmap ? offset + srcY * stride + (srcX >> 3) : offset + srcY * stride + srcX * BPP
  const rowBytes = bitmap ? Math.ceil((bitOffset + srcWidth) / 8) : srcWidth * BPP
  const length = (srcHeight - 1) * stride + rowBytes
  if (record.mapping.size > 0 && byteOffset + length > record.mapping.size) return ctx.error(ERROR.Value, offset)
  schedule_put(ctx, record, {
    drawable, target, byteOffset, length, stride, x: dstX, y: dstY, width: srcWidth, height: srcHeight, sendEvent, bitmap, bitOffset,
  })
  return null
}
const schedule_put = (ctx, record, request) => {
  const mapping = record.mapping
  mapping.refs += 1
  const release = () => {
    mapping.refs = Math.max(0, mapping.refs - 1)
    try_unmap(ctx.state, mapping)
    return null
  }
  Promise.resolve().then(async () => {
    const pointer = await mapping_pointer(ctx.state, mapping)
    if (pointer === null) return reject(ctx, record.id)
    if (request.byteOffset + request.length > mapping.size) return push_error(ctx, ERROR.Value, request.byteOffset)
    const image = drawables_of(ctx.state).drawable_image(ctx.state, request.target)
    const renderer = render_of(ctx.state).renderer_of(ctx.state)
    if (image === null || renderer === null) return null
    drawables_of(ctx.state).mark_painted(request.target)
    bind_segment(ctx.state, request.target, mapping)
    mark_damage(ctx.state, request.drawable, request.x, request.y, request.width, request.height)
    await queue_upload(ctx.state, renderer, image, request, pointer)
    if (request.sendEvent) send_completion(ctx, record, request)
    return null
  }).then(release, release)
}
const send_completion = (ctx, record, request) => {
  // The upload is deferred, so the event leaves after later requests. xcb
  // rejects an event whose sequence is older than the last request it read.
  ctx.client.out.push(completion_event(ctx.client.sequence, {
    eventBase: ctx.extension.firstEvent,
    drawable: request.drawable,
    minor: MIT_SHM.PutImage,
    major: ctx.extension.major,
    shmseg: record.id,
    offset: request.byteOffset,
  }, ctx.client.little))
  return null
}
const pack_bits = (pixels, width, height, planeMask) => {
  const stride = Math.ceil(width / 32) * 4
  const out = new Uint8Array(stride * height)
  const view = new DataView(pixels.buffer, pixels.byteOffset, pixels.byteLength)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const value = view.getUint32((y * width + x) * BPP, true)
      if ((value & planeMask) !== 0) out[y * stride + (x >> 3)] |= 0x80 >> (x & 7)
    }
  }
  return out
}
const mask_pixels = (pixels, width, height, planeMask, depth) => {
  const keep = depth === 32 ? 0xffffffff : 0x00ffffff
  const out = new Uint8Array(width * height * BPP)
  const view = new DataView(out.buffer)
  for (let index = 0; index < width * height; index++) {
    const at = index * BPP
    const value = (pixels[at] | (pixels[at + 1] << 8) | (pixels[at + 2] << 16) | (pixels[at + 3] << 24)) >>> 0
    view.setUint32(at, (value & planeMask & keep) >>> 0, true)
  }
  return out
}
const encode = (pixels, width, height, format, planeMask, depth) =>
  format === XYBITMAP ? pack_bits(pixels, width, height, planeMask) : mask_pixels(pixels, width, height, planeMask, depth)
const get_image = (ctx, r) => {
  const drawable = r.u32(), x = r.i16(), y = r.i16()
  const width = r.u16(), height = r.u16(), planeMask = r.u32(), format = r.u8()
  r.skip(3)
  const shmseg = r.u32(), offset = r.u32()
  const target = ctx.res(drawable, 'drawable')
  if (target === null) return ctx.error(ERROR.Drawable, drawable)
  const record = ctx.res(shmseg, 'segment')
  if (record === null) return bad_seg(ctx, shmseg)
  if (record.readOnly) return ctx.error(ERROR.Access, shmseg)
  if (format !== XYBITMAP && format !== ZPIXMAP) return ctx.error(ERROR.Match, 0)
  if (format === ZPIXMAP && target.depth !== 24 && target.depth !== 32) return ctx.error(ERROR.Match, 0)
  if (!(width > 0) || !(height > 0)) return ctx.error(ERROR.Value, 0)
  const depth = format === XYBITMAP ? 1 : target.depth
  const needed = format === XYBITMAP ? Math.ceil(width / 32) * 4 * height : width * height * BPP
  if (record.mapping.size > 0 && offset + needed > record.mapping.size) return ctx.error(ERROR.Value, offset)
  schedule_get(ctx, record, { target, x, y, width, height, planeMask, format, depth, offset, needed })
  return null
}
// The pixels a capture client reads must be the frame the compositor would show,
// so the read joins core GetImage's deferred readback queue: that queue composes
// (and syncs a direct-scanned surface) before it reads anything back.
const hold_mapping = (state, mapping) => {
  mapping.refs += 1
  let held = true
  return () => {
    if (held !== true) return null
    held = false
    mapping.refs = Math.max(0, mapping.refs - 1)
    return try_unmap(state, mapping)
  }
}
const get_reply = (ctx, request) => {
  ctx.client.out.push(ctx.reply(request.depth, (w) => w.u32(request.target.visual ?? 0).u32(0).pad(16)))
  return null
}
const get_sink = (ctx, record, request, at) => async (pixels) => {
  const bytes = encode(pixels, request.width, request.height, request.format, request.planeMask, request.depth)
  const wrote = await writeMemory(at, bytes).catch(the_error)
  if (wrote instanceof Error) {
    reject(ctx, record.id)
    return false
  }
  get_reply(ctx, request)
  return true
}
const abandon = (release, value) => (release(), value)
const empty_pixels = (request) => new Uint8Array(request.width * request.height * BPP)
const read_request = (ctx, request, sink, release) => {
  const render = render_of(ctx.state)
  if (render.renderer_of(ctx.state) === null) return Promise.resolve(sink(empty_pixels(request))).then(release)
  return render.queue_readback(ctx.state, {
    drawable: request.target, x: request.x, y: request.y, width: request.width, height: request.height,
    format: request.format, depth: request.depth, sink, done: release,
  })
}
const prepare_get = async (ctx, record, request, release) => {
  const pointer = await mapping_pointer(ctx.state, record.mapping)
  if (pointer === null) return abandon(release, reject(ctx, record.id))
  if (request.offset + request.needed > record.mapping.size) return abandon(release, push_error(ctx, ERROR.Value, request.offset))
  const at = await ptr_at(ctx.state, pointer, request.offset)
  if (at === null) return abandon(release, reject(ctx, record.id))
  return read_request(ctx, request, get_sink(ctx, record, request, at), release)
}
const schedule_get = (ctx, record, request) => {
  const release = hold_mapping(ctx.state, record.mapping)
  const failed = () => (release(), null)
  Promise.resolve().then(() => prepare_get(ctx, record, request, release)).catch(failed)
}
const create_pixmap = (ctx, r) => {
  const pixmap = r.u32(), drawable = r.u32()
  const width = r.u16(), height = r.u16(), depth = r.u8()
  r.skip(3)
  const shmseg = r.u32(), offset = r.u32()
  const record = ctx.res(shmseg, 'segment')
  if (record === null) return bad_seg(ctx, shmseg)
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(ERROR.Drawable, drawable)
  if (!client_owns(ctx.client, pixmap) || ctx.state.resources.has(pixmap)) return ctx.error(ERROR.IDChoice, pixmap)
  if (!(width > 0) || !(height > 0)) return ctx.error(ERROR.Value, pixmap)
  if (depth !== 1 && depth !== 24 && depth !== 32) return ctx.error(ERROR.Match, 0)
  const bitmap = depth === 1
  const stride = bitmap ? bitmap_line(width) : width * BPP
  const length = stride * height
  if (record.mapping.size > 0 && offset + length > record.mapping.size) return ctx.error(ERROR.Value, offset)
  add_resource(ctx.state, ctx.client, pixmap, { type: 'pixmap', depth, width, height, drawable: true, backend: null })
  const target = ctx.state.resources.get(pixmap)
  // The renderer owns the pixels, so the segment is a shadow; ShmGetImage flushes it back.
  target.shm = { mapping: record.mapping, offset }
  bind_segment(ctx.state, target, record.mapping)
  schedule_put(ctx, record, {
    drawable: pixmap, target, byteOffset: offset, length, stride, x: 0, y: 0, width, height, bitmap,
  })
  return null
}
const fd_mapping = (state, fd) => {
  const mapping = { kind: 'mmap', shmid: 0, size: 0, pointer: null, attaches: 0, refs: 0, errorSent: false }
  mapping.promise = map_fd(state, mapping, fd)
  return mapping
}
const map_fd = async (state, mapping, fd) => {
  const shim = await shim_or_null(state)
  if (shim === null) return null
  const size = await shim.fd_size(fd).catch(the_minus_one)
  const pointer = size > 0 ? await shim.mmap(size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0).catch(the_null) : null
  await shim.close(fd).catch(the_minus_one)
  if (!live_pointer(pointer)) return null
  mapping.size = size, mapping.pointer = pointer
  if (mapping.attaches === 0 && mapping.refs === 0) try_unmap(state, mapping)
  return pointer
}
const attach_fd = (ctx, r) => {
  const shmseg = r.u32(), readOnly = r.u8() !== 0
  r.skip(3)
  if (!client_owns(ctx.client, shmseg)) return ctx.error(ERROR.Value, shmseg)
  if (ctx.state.resources.has(shmseg)) return ctx.error(ERROR.Access, shmseg)
  const fd = ctx.req.fds[0]
  if (fd === undefined) return ctx.error(ERROR.Access, shmseg)
  add_segment(ctx, shmseg, fd_mapping(ctx.state, fd), readOnly)
  return null
}

const create_segment = (ctx, r) => {
  const shmseg = r.u32(), size = r.u32()
  r.skip(4)
  if (!client_owns(ctx.client, shmseg)) return ctx.error(ERROR.Value, shmseg)
  if (ctx.state.resources.has(shmseg)) return ctx.error(ERROR.Access, shmseg)
  if (size === 0) return ctx.error(ERROR.Value, shmseg)
  Promise.resolve().then(async () => {
    const shim = await shim_or_null(ctx.state)
    if (shim === null) return push_error(ctx, ERROR.Alloc, shmseg)
    const fd = await shim.memfd_create('dominux-shm', size).catch(the_minus_one)
    if (fd < 0) return push_error(ctx, ERROR.Alloc, shmseg)
    const server_fd = await shim.open(`/proc/self/fd/${fd}`, 2, 0).catch(the_minus_one)
    if (server_fd < 0) {
      await shim.close(fd).catch(the_minus_one)
      return push_error(ctx, ERROR.Alloc, shmseg)
    }
    add_segment(ctx, shmseg, fd_mapping(ctx.state, server_fd), false)
    return ctx.reply_fd(1, fd)
  }).catch(the_error)
  return null
}
