import { open_channel } from './x11/channel.js'
import { concat, intern_atom as intern_atom_request, parse_setup, setup_request, u32_at } from './x11/wire.js'

export * as dri3 from './x11/dri3.js'
export * as present from './x11/present.js'

const SETUP_PREFIX_BYTES = 8
const X11_SOCKET_DIR = '/tmp/.X11-unix'
const DISPLAY_PATTERN = /^(?:unix\/)?([^:]*):(\d+)(?:\.\d+)?$/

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

export const connect = async ({ display, socket, shim } = {}) => {
  const path = socket ?? socket_of(display)
  if (path === null) throw new Error('x11: connect needs a display or socket')
  const channel = await open_channel(path, shim)
  await channel.send(setup_request())
  const setup = parse_setup(await read_setup_packet(channel))
  return connection_of(path, channel, setup)
}

const read_setup_packet = async (channel) => {
  const prefix = await channel.receive(SETUP_PREFIX_BYTES)
  const words = prefix[6] | (prefix[7] << 8)
  return words === 0 ? prefix : concat([prefix, await channel.receive(words * 4)])
}

const connection_of = (socket, channel, setup) => ({
  socket,
  shim: channel.shim,
  fd: channel.fd,
  channel,
  screen: screen_of(setup),
  root: setup.root,
  id_base: setup.id_base,
  id_mask: setup.id_mask,
  visual: setup.visual,
  depth: setup.depth,
  max_request: setup.max_request,
  send: (packet) => channel.send(packet),
  roundtrip: (packet) => roundtrip(channel, packet),
  intern_atoms: (names) => intern_atoms(channel, names),
  intern_atom: async (name) => (await intern_atoms(channel, [name]))[name],
  pump: () => channel.pump(),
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
})
