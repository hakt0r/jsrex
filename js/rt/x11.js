import { open_channel } from './x11/channel.js'
import { load_auth } from './x11/auth.js'
import { concat, intern_atom as intern_atom_request, parse_setup, read_setup_packet, setup_request, u32_at } from './x11/wire.js'
import { env, readFile } from 'rt:io'

export * as dri3 from './x11/dri3.js'
export * as present from './x11/present.js'
export {
  COOKIE_NAME,
  cookie_from_xauthority,
  display_number,
  load_auth,
  normalize_auth,
  xauthority_path,
} from './x11/auth.js'

const X11_SOCKET_DIR = '/tmp/.X11-unix'
const DISPLAY_PATTERN = /^(?:unix\/)?([^:]*):(\d+)(?:\.\d+)?$/
const TCP_DISPLAY_BASE = 6000

export const error_text = (packet) => {
  const code = packet[1]
  const sequence = packet[2] | (packet[3] << 8)
  const value = (packet[4] | (packet[5] << 8) | (packet[6] << 16) | (packet[7] << 24)) >>> 0
  return `X error code=${code} seq=${sequence} value=${value}`
}

export const roundtrip = async (channel, packet) => {
  await channel.send(packet)
  for (;;) {
    const reply = await channel.read_packet()
    if (reply[0] === 1) return reply
    if (reply[0] === 0) throw new Error(`x11: ${error_text(reply)}`)
    if (typeof channel.stash === 'function') channel.stash(reply)
  }
}

export const intern_atoms = async (channel, names) => {
  const atoms = {}
  for (const name of names) {
    const reply = await roundtrip(channel, intern_atom_request(name))
    atoms[name] = u32_at(reply, 8)
  }
  return atoms
}

export const socket_of = (display) => {
  if (!display) return null
  if (display.startsWith('/')) return display
  const match = DISPLAY_PATTERN.exec(display)
  if (match === null) return null
  if (match[1] !== '') throw new Error(`x11: display ${display} is not a local socket`)
  return `${X11_SOCKET_DIR}/X${match[2]}`
}

export const tcp_of = (display) => {
  if (!display) return null
  const match = DISPLAY_PATTERN.exec(display)
  if (match === null || match[1] === '') return null
  return { host: match[1], port: TCP_DISPLAY_BASE + Number(match[2]) }
}

const endpoint_of = ({ display, socket, host, port, transport }) => {
  if (socket) return { socket, label: socket }
  if (host !== undefined || port !== undefined) {
    const target = { host: host ?? '127.0.0.1', port: port ?? TCP_DISPLAY_BASE }
    return { ...target, label: `${target.host}:${target.port}` }
  }
  if (transport === 'tcp' && display) {
    const local = DISPLAY_PATTERN.exec(display)
    if (local === null) throw new Error(`x11: display ${display} is not a valid TCP display`)
    const target = { host: local[1] === '' ? '127.0.0.1' : local[1], port: TCP_DISPLAY_BASE + Number(local[2]) }
    return { ...target, label: `${target.host}:${target.port}` }
  }
  const remote = tcp_of(display)
  if (remote !== null) return { ...remote, label: `${remote.host}:${remote.port}` }
  const path = socket_of(display)
  if (path === null) throw new Error('x11: connect needs a display or socket')
  return { socket: path, label: path }
}

export const endpoint = endpoint_of

export const connect = async ({
  display, socket, auth, xauthority, read_file, env: read_env,
  connect: connector, unix, tcp, tcp_connect, transport, host, port, timeout_ms, recv_timeout_ms,
  recv_deadline_ms, send_timeout_ms, require_auth = false,
} = {}) => {
  const target = endpoint_of({ display, socket, host, port, transport })
  const channel = await open_channel(target, {
    connect: connector,
    unix,
    tcp,
    tcp_connect,
    timeout_ms,
    recv_timeout_ms,
    recv_deadline_ms,
    send_timeout_ms,
  })
  const resolved = await load_auth({
    auth,
    xauthority,
    display,
    socket: target.socket,
    env: read_env ?? env,
    read_file: read_file ?? readFile,
    require_auth,
  })
  if (resolved instanceof Error) {
    await channel.close().catch(() => {})
    throw resolved
  }
  try {
    await channel.send(setup_request(resolved))
    const setup = parse_setup(await read_setup_packet(channel))
    return connection_of(target.label, channel, setup, resolved)
  } catch (error) {
    await channel.close().catch(() => {})
    throw error
  }
}

const connection_of = (socket, channel, setup, auth) => ({
  socket,
  fd: channel.fd,
  channel,
  screen: screen_of(setup),
  root: setup.root,
  id_base: setup.id_base,
  id_mask: setup.id_mask,
  visual: setup.visual,
  depth: setup.depth,
  max_request: setup.max_request,
  image_byte_order: setup.image_byte_order,
  min_keycode: setup.min_keycode,
  max_keycode: setup.max_keycode,
  auth: auth === null ? null : { name: auth.name },
  send: (packet, fds) => channel.send(packet, fds),
  roundtrip: (packet) => roundtrip(channel, packet),
  intern_atoms: (names) => intern_atoms(channel, names),
  intern_atom: async (name) => (await intern_atoms(channel, [name]))[name],
  pump: (options) => channel.pump(options),
  wait: (ms) => channel.wait(ms),
  close: () => channel.close(),
  alive: () => channel.alive(),
})

const screen_of = (setup) => ({
  index: setup.screen,
  width: setup.width,
  height: setup.height,
  root: setup.root,
  visual: setup.visual,
  depth: setup.depth,
  depths: setup.depths ?? [],
})

export { concat }
