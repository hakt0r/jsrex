import { writeMemory } from 'rt:ffi'
import { concat, request, u8, u16, u32 } from './wire.js'

const FD_BYTES = 4
const the_noop = () => {}

export const query_version = (major, client_major = 1, client_minor = 4) =>
  request(major, 0, concat([u32(client_major), u32(client_minor)]))

export const open = (major, root = 0) =>
  request(major, 1, concat([u32(root), u32(0)]))

export const pixmap_from_buffer = (major, { pixmap, drawable, size, width, height, stride, depth = 24, bpp = 32 }) =>
  request(major, 2, concat([
    u32(pixmap), u32(drawable), u32(size),
    u16(width), u16(height), u16(stride), u8(depth), u8(bpp),
  ]))

export const buffer_from_pixmap = (major, pixmap) => request(major, 3, u32(pixmap))

export const fence_from_fd = (major, { drawable, fence, triggered = false }) =>
  request(major, 4, concat([u32(drawable), u32(fence), u8(triggered ? 1 : 0), new Uint8Array(3)]))

const fd_bytes = (fds) => {
  const bytes = new Uint8Array(Math.max(1, fds.length) * FD_BYTES)
  const view = new DataView(bytes.buffer)
  fds.forEach((fd, index) => view.setInt32(index * FD_BYTES, fd, true))
  return bytes
}

const send_all = async (connection, shim, pointer, length, fd_block, fd_count) => {
  let sent = 0
  while (sent < length) {
    const at = await shim.ptr_offset(pointer, sent)
    const count = sent === 0
      ? await shim.send_fds(connection.fd, at, length, fd_block, fd_count)
      : await shim.send(connection.fd, at, length - sent)
    if (count <= 0) throw new Error('x11: the server rejected the fd-bearing request')
    sent += count
  }
}

// DRI3 attaches its descriptor with SCM_RIGHTS to the request bytes themselves;
// the server reads the pair with recvmsg and hands the fd to the matching handler.
export const send_with_fds = async (connection, packet, fds = []) => {
  const shim = connection.shim
  if (typeof shim.send_fds !== 'function') throw new Error('x11: the shim cannot pass file descriptors')
  const pointer = await shim.alloc(packet.length)
  const fd_block = await shim.alloc(Math.max(1, fds.length) * FD_BYTES)
  try {
    await writeMemory(pointer, packet)
    await writeMemory(fd_block, fd_bytes(fds))
    await send_all(connection, shim, pointer, packet.length, fd_block, fds.length)
  } finally {
    await shim.free(fd_block).catch(the_noop)
    await shim.free(pointer).catch(the_noop)
  }
}
