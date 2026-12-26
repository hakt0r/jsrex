// RANDR — read replies, monitors, providers and per-CRTC gamma.

import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import {
  RANDR_CONNECTION,
  RANDR_ERROR,
  RANDR_ROTATION,
  RANDR_SET_CONFIG,
} from 'rt:x11/server/protocol/randr.js'
import {
  active_outputs_of,
  config_time,
  crtc_exists,
  crtcs_of,
  mode_ids_of,
  mode_of,
  modes_of,
  output_active,
  output_of,
  outputs_of,
  possible_crtcs_of,
  possible_rotations_of,
  rotation_of,
  touch_config,
} from './randr-outputs.js'
import { emit_screen_change } from './randr-events.js'

const PROVIDER_ID = 1
const PROVIDER_NAME = 'modesetting'
const GAMMA_SIZE = 256
const encoder = new TextEncoder()

export const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const [major, minor] = ctx.extension.version
  const version = client_major === major
    ? [major, Math.min(client_minor, minor)]
    : (client_major < major ? [client_major, 0] : [major, minor])
  return ctx.reply(0, (w) => { w.u32(version[0]); w.u32(version[1]) })
}

// XRRModeInfo.dotClock is in Hz: X clients divide it by 1e6 for the MHz in
// `xrandr --verbose`, which is why the kernel's kHz value needs a x1000.
const write_mode = (w, mode) => {
  w.u32(mode.id).u16(mode.width).u16(mode.height).u32(Math.round(mode.clock))
  w.u16(mode.hsyncStart).u16(mode.hsyncEnd).u16(mode.htotal).u16(mode.hskew)
  w.u16(mode.vsyncStart).u16(mode.vsyncEnd).u16(mode.vtotal).u16(mode.name.length)
  w.u32(0)
}

const names_bytes = (modes) => modes.reduce((sum, mode) => sum + mode.name.length, 0)

const screen_resources_reply = (ctx) => {
  const state = ctx.state
  const outputs = outputs_of(state)
  const crtcs = crtcs_of(state)
  const modes = modes_of(state)
  return ctx.reply(0, (w) => {
    w.u32(state.time).u32(config_time(state))
    w.u16(crtcs.length).u16(outputs.length).u16(modes.length).u16(names_bytes(modes)).pad(8)
    for (const crtc of crtcs) w.u32(crtc)
    for (const output of outputs) w.u32(output.id)
    for (const mode of modes) write_mode(w, mode)
    for (const mode of modes) w.string8(mode.name)
  })
}

// Reading the connector table is the client's request, not a rescan: a hotplug
// re-read is I/O and belongs to the server loop, never to reply ordering.
export const screen_resources = (ctx, r) => {
  r.u32()
  return screen_resources_reply(ctx)
}

export const output_info = (ctx, r) => {
  const id = r.u32()
  r.u32()
  const output = output_of(ctx.state, id)
  if (output === null) return ctx.error(RANDR_ERROR.BadRROutput, id)
  const connected = output.connected !== false
  const status = connected ? RANDR_CONNECTION.Connected : RANDR_CONNECTION.Disconnected
  const name = output.name ?? ''
  const name_bytes = encoder.encode(name)
  const crtcs = connected ? possible_crtcs_of(output) : []
  const crtc = output_active(output) ? output.crtc : 0
  const modes = connected ? mode_ids_of(ctx.state, output) : []
  return ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u32(crtc).u32(output.mmWidth ?? 0).u32(output.mmHeight ?? 0)
    w.u8(status).u8(0)
    w.u16(crtcs.length).u16(modes.length).u16(0).u16(0).u16(name_bytes.length)
    for (const candidate of crtcs) w.u32(candidate)
    for (const mode of modes) w.u32(mode)
    w.bytes(name_bytes)
  })
}

export const list_output_properties = (ctx, r) => {
  const output = output_of(ctx.state, r.u32())
  const properties = output?.properties ?? []
  return ctx.reply(0, (w) => {
    w.u16(properties.length).pad(22)
    for (const atom of properties) w.u32(atom)
  })
}

export const query_output_property = (ctx, r) => {
  const output = output_of(ctx.state, r.u32())
  r.u32()
  return ctx.reply(output === null ? 0 : 1, (w) => {
    w.u8(0).pad(3)
    w.u32(0).pad(16)
  })
}

export const get_output_property = (ctx, r) => {
  const output = output_of(ctx.state, r.u32())
  const property = r.u32()
  r.u32()
  r.u32()
  r.u32()
  const remove = r.u8()
  r.pad(3)
  const values = output?.propertyValues?.get?.(property) ?? null
  if (remove === 1) output?.propertyValues?.delete?.(property)
  const data = values?.data ?? new Uint8Array(0)
  return ctx.reply(0, (w) => {
    w.u32(values?.type ?? 0).u32(0).u32(data.length / Math.max(1, (values?.format ?? 8) / 8))
    w.u8(values?.format ?? 0).pad(11)
    w.bytes(data)
  })
}

export const crtc_info = (ctx, r) => {
  const id = r.u32()
  r.u32()
  if (!crtc_exists(ctx.state, id)) return ctx.error(RANDR_ERROR.BadRRCrtc, id)
  const outputs = outputs_of(ctx.state)
  const attached = outputs.filter((output) => output.crtc === id && output_active(output))
  const possible = outputs.filter((output) =>
    output.connected !== false && (output.crtc === id || possible_crtcs_of(output).includes(id)))
  const primary = attached[0] ?? outputs.find((output) => output.crtc === id) ?? null
  const active = attached.length > 0 && primary !== null
  const mode = active ? mode_of(ctx.state, primary) : null
  const enabled = active && mode !== null
  return ctx.reply(RANDR_SET_CONFIG.Success, (w) => {
    w.u32(ctx.state.time)
    w.i16(enabled ? primary.x ?? 0 : 0).i16(enabled ? primary.y ?? 0 : 0)
    w.u16(enabled ? primary.width ?? 0 : 0).u16(enabled ? primary.height ?? 0 : 0)
    w.u32(enabled ? mode.id : 0)
    w.u16(active ? rotation_of(primary) : RANDR_ROTATION.Rotate0)
    w.u16(active ? possible_rotations_of(primary) : RANDR_ROTATION.Rotate0)
    w.u16(attached.length).u16(possible.length)
    for (const output of attached) w.u32(output.id)
    for (const output of possible) w.u32(output.id)
  })
}

export const screen_info = (ctx, r) => {
  r.u32()
  const screen = ctx.state.screen
  return ctx.reply(RANDR_ROTATION.Rotate0, (w) => {
    w.u32(screen.root).u32(ctx.state.time).u32(config_time(ctx.state))
    w.u16(1).u16(0).u16(RANDR_ROTATION.Rotate0).u16(0).u16(0).pad(2)
    w.u16(screen.width).u16(screen.height)
    w.u16(screen.mmWidth).u16(screen.mmHeight)
  })
}

export const screen_size_range = (ctx) =>
  ctx.reply(0, (w) => w.u16(1).u16(1).u16(ctx.state.screen.width).u16(ctx.state.screen.height))

const resize_request = (r) => {
  r.u32()
  const width = r.u16()
  const height = r.u16()
  const mmWidth = r.u32()
  const mmHeight = r.u32()
  return { width, height, mmWidth, mmHeight }
}

// The driven layout is the floor: a client may grow the root framebuffer for an
// upcoming mode, but it can never shrink it below the active outputs.
export const set_screen_size = (ctx, r) => {
  const request = resize_request(r)
  const hook = ctx.state.hooks.ext?.randr?.resize
  if (typeof hook !== 'function') return null
  if (hook(ctx.state, request) !== true) return null
  touch_config(ctx.state)
  emit_screen_change(ctx.state)
  ctx.state.flushRequested = true
  return null
}

export const set_screen_config = (ctx, r) => {
  r.u32()
  r.u32()
  r.u32()
  r.u16()
  r.u16()
  r.u16()
  r.skip(2)
  return ctx.reply(RANDR_SET_CONFIG.Success, (w) => w.u32(ctx.state.time))
}

const monitor_entry = (ctx, output) => ({
  name: ctx.atom(output.name !== undefined && output.name.length > 0 ? output.name : `output-${output.id}`),
  primary: output.primary === true,
  x: output.x ?? 0,
  y: output.y ?? 0,
  width: output.width ?? 0,
  height: output.height ?? 0,
  mmWidth: output.mmWidth ?? 0,
  mmHeight: output.mmHeight ?? 0,
  outputs: [output.id],
})

const fallback_monitor = (ctx) => {
  const screen = ctx.state.screen
  return {
    name: ctx.atom('default'),
    primary: true,
    x: 0,
    y: 0,
    width: screen.width,
    height: screen.height,
    mmWidth: screen.mmWidth,
    mmHeight: screen.mmHeight,
    outputs: outputs_of(ctx.state).map((output) => output.id),
  }
}

export const monitors = (ctx, r) => {
  r.u32()
  r.u8()
  r.skip(3)
  const active = active_outputs_of(ctx.state)
  const entries = active.length > 0
    ? active.map((output) => monitor_entry(ctx, output))
    : [fallback_monitor(ctx)]
  const total = entries.reduce((sum, entry) => sum + entry.outputs.length, 0)
  return ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u32(entries.length).u32(total).pad(12)
    for (const entry of entries) {
      w.u32(entry.name)
      w.u8(entry.primary ? 1 : 0).u8(1).u16(entry.outputs.length)
      w.i16(entry.x).i16(entry.y).u16(entry.width).u16(entry.height)
      w.u32(entry.mmWidth).u32(entry.mmHeight)
      for (const id of entry.outputs) w.u32(id)
    }
  })
}

export const get_output_primary = (ctx, r) => {
  r.u32()
  const output = outputs_of(ctx.state).find((candidate) => candidate.primary)
  return ctx.reply(0, (w) => w.u32(ctx.state.randrPrimary ?? output?.id ?? 0))
}

// We drive KMS directly, so the provider is the modesetting one. mpv and
// modern toolkits enable XPresent only when a provider name matches a known
// Mesa driver, which is what makes Direct Present reach PresentPixmap.
export const providers = (ctx) =>
  ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u16(1).u16(0).pad(16).u32(PROVIDER_ID)
  })

export const provider_info = (ctx, r) => {
  const id = r.u32()
  r.u32()
  if (id !== PROVIDER_ID) return ctx.error(RANDR_ERROR.BadRRProvider, id)
  const crtcs = crtcs_of(ctx.state)
  const outputs = outputs_of(ctx.state).map((output) => output.id)
  return ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u32(0)
    w.u16(crtcs.length).u16(outputs.length).u16(0).u16(PROVIDER_NAME.length)
    w.pad(8)
    for (const crtc of crtcs) w.u32(crtc)
    for (const output of outputs) w.u32(output)
    w.string8(PROVIDER_NAME)
    w.align()
  })
}

const gamma_of = (state, crtc) => {
  state.randrGamma ??= new Map()
  const stored = state.randrGamma.get(crtc)
  if (stored !== undefined) return stored
  const zero = () => Array.from({ length: GAMMA_SIZE }, () => 0)
  return { red: zero(), green: zero(), blue: zero() }
}

const read_gamma = (r, size) => Array.from({ length: size }, () => r.u16())

export const crtc_gamma_size = (ctx, r) => {
  const crtc = r.u32()
  if (!crtc_exists(ctx.state, crtc)) return ctx.error(RANDR_ERROR.BadRRCrtc, crtc)
  return ctx.reply(0, (w) => w.u16(GAMMA_SIZE).pad(22))
}

export const crtc_gamma = (ctx, r) => {
  const crtc = r.u32()
  if (!crtc_exists(ctx.state, crtc)) return ctx.error(RANDR_ERROR.BadRRCrtc, crtc)
  const gamma = gamma_of(ctx.state, crtc)
  return ctx.reply(0, (w) => {
    w.u16(GAMMA_SIZE).pad(22)
    for (const value of gamma.red) w.u16(value)
    for (const value of gamma.green) w.u16(value)
    for (const value of gamma.blue) w.u16(value)
  })
}

export const set_crtc_gamma = (ctx, r) => {
  const crtc = r.u32()
  const size = r.u16()
  r.skip(2)
  if (!crtc_exists(ctx.state, crtc)) return ctx.error(RANDR_ERROR.BadRRCrtc, crtc)
  if (size !== GAMMA_SIZE) return ctx.error(ERROR.Value, size)
  const red = read_gamma(r, size)
  const green = read_gamma(r, size)
  const blue = read_gamma(r, size)
  ctx.state.randrGamma ??= new Map()
  ctx.state.randrGamma.set(crtc, { red, green, blue })
  return null
}

export const get_crtc_transform = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => w.pad(88))
}

export const get_panning = (ctx, r) => {
  const id = r.u32()
  const outputs = outputs_of(ctx.state)
  const output = outputs.find((candidate) => candidate.crtc === id && output_active(candidate)) ??
    outputs.find((candidate) => candidate.crtc === id)
  return ctx.reply(RANDR_SET_CONFIG.Success, (w) => {
    w.u32(ctx.state.time)
    w.u16(0).u16(0).u16(output?.width ?? 0).u16(output?.height ?? 0)
    w.u16(0).u16(0).u16(0).u16(0)
    w.i16(0).i16(0).i16(0).i16(0)
  })
}
