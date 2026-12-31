import { concat, request, u8, u16, u32 } from './wire.js'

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

// DRI3 attaches its descriptor with SCM_RIGHTS to the request bytes themselves;
// the server reads the pair with recvmsg and hands the fd to the matching handler.
export const send_with_fds = async (connection, packet, fds = []) => {
  const sender = typeof connection.channel?.send === 'function'
    ? (bytes, descriptors) => connection.channel.send(bytes, descriptors)
    : typeof connection.send === 'function'
    ? (bytes, descriptors) => connection.send(bytes, descriptors)
    : null
  if (sender === null) throw new Error('x11: the connection cannot pass file descriptors')
  await sender(packet, fds)
}
