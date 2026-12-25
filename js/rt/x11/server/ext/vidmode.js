// XFree86-VidModeExtension 2.2 — the active mode line, gamma state and
// permissions Chromium/Mesa read for glXGetMscRateOML.

import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { VIDMODE, VIDMODE_NAME, VIDMODE_PERMISSION, VIDMODE_VERSION } from 'rt:x11/server/protocol/vidmode.js'

const DEFAULT_HBLANK = 160
const DEFAULT_VBLANK = 40
const DEFAULT_REFRESH = 60
const DEFAULT_GAMMA = 10000

export const extension = {
  name: VIDMODE_NAME,
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case VIDMODE.QueryVersion: return query_version(ctx)
      case VIDMODE.GetModeLine: return get_mode_line(ctx, r)
      case VIDMODE.SwitchMode: return switch_mode(ctx, r)
      case VIDMODE.GetAllModeLines: return get_all_mode_lines(ctx, r)
      case VIDMODE.SetClientVersion: return set_client_version(ctx, r)
      case VIDMODE.SetGamma: return set_gamma(ctx, r)
      case VIDMODE.GetGamma: return get_gamma(ctx, r)
      case VIDMODE.GetPermissions: return get_permissions(ctx, r)
      default: return ctx.bad()
    }
  },
}

const hook_mode = (state) => state.hooks.ext?.vidmode?.mode?.(state) ?? null

const randr_outputs = (state) => state.hooks.ext?.randr?.outputs?.(state) ?? null

const output_mode = (state) => {
  const outputs = randr_outputs(state)
  if (!Array.isArray(outputs)) return null
  const output = outputs.find((entry) => entry.active === true) ??
    outputs.find((entry) => entry.primary === true) ??
    outputs.find((entry) => entry.connected !== false) ?? null
  if (output === null) return null
  return output.mode ?? { hdisplay: output.width, vdisplay: output.height, vrefresh: output.refresh }
}

const timing_of = (raw, screen) => {
  const hdisplay = raw?.hdisplay > 0 ? raw.hdisplay : screen.width
  const vdisplay = raw?.vdisplay > 0 ? raw.vdisplay : screen.height
  const refresh = raw?.vrefresh > 0 ? raw.vrefresh : DEFAULT_REFRESH
  const htotal = raw?.htotal > 0 ? raw.htotal : hdisplay + DEFAULT_HBLANK
  const vtotal = raw?.vtotal > 0 ? raw.vtotal : vdisplay + DEFAULT_VBLANK
  return {
    dotclock: raw?.clock > 0 ? raw.clock : Math.round((htotal * vtotal * refresh) / 1000),
    hdisplay,
    hsyncstart: raw?.hsyncStart > 0 ? raw.hsyncStart : hdisplay + 8,
    hsyncend: raw?.hsyncEnd > 0 ? raw.hsyncEnd : hdisplay + 16,
    htotal,
    hskew: raw?.hskew ?? 0,
    vdisplay,
    vsyncstart: raw?.vsyncStart > 0 ? raw.vsyncStart : vdisplay + 1,
    vsyncend: raw?.vsyncEnd > 0 ? raw.vsyncEnd : vdisplay + 4,
    vtotal,
    flags: raw?.flags ?? 0,
  }
}

const active_mode = (state) => timing_of(hook_mode(state) ?? output_mode(state), state.screen)

const timing_key = (mode) =>
  [mode.dotclock, mode.hdisplay, mode.hsyncstart, mode.hsyncend, mode.htotal,
    mode.vdisplay, mode.vsyncstart, mode.vsyncend, mode.vtotal].join(':')

const all_modes = (state) => {
  const outputs = randr_outputs(state)
  const raw = Array.isArray(outputs) ? outputs.flatMap((output) => Array.isArray(output.modes) ? output.modes : []) : []
  const active = active_mode(state)
  const timed = raw.map((mode) => timing_of(mode, state.screen))
  const unique = new Map([[timing_key(active), active]])
  for (const mode of timed) unique.set(timing_key(mode), mode)
  return [...unique.values()]
}

const screen_error = (ctx, screen) => (screen === 0 ? null : ctx.error(ERROR.Value, screen))

const read_screen = (r) => {
  const screen = r.u16()
  r.skip(2)
  return screen
}

const query_version = (ctx) =>
  ctx.reply(0, (w) => w.u16(VIDMODE_VERSION[0]).u16(VIDMODE_VERSION[1]).pad(20))

const write_mode_line = (w, mode) => {
  w.u32(mode.dotclock)
  w.u16(mode.hdisplay).u16(mode.hsyncstart).u16(mode.hsyncend).u16(mode.htotal).u16(mode.hskew)
  w.u16(mode.vdisplay).u16(mode.vsyncstart).u16(mode.vsyncend).u16(mode.vtotal).u16(0)
  w.u32(mode.flags).u32(0).u32(0).u32(0).u32(0)
}

const get_mode_line = (ctx, r) => {
  const error = screen_error(ctx, read_screen(r))
  if (error !== null) return error
  const mode = active_mode(ctx.state)
  return ctx.reply(0, (w) => write_mode_line(w, mode))
}

const write_mode_info = (w, mode) => {
  w.u32(mode.dotclock)
  w.u16(mode.hdisplay).u16(mode.hsyncstart).u16(mode.hsyncend).u16(mode.htotal).u32(mode.hskew)
  w.u16(mode.vdisplay).u16(mode.vsyncstart).u16(mode.vsyncend).u16(mode.vtotal)
  w.u32(0).u32(mode.flags).u32(0).u32(0).u32(0).u32(0)
}

const get_all_mode_lines = (ctx, r) => {
  const error = screen_error(ctx, read_screen(r))
  if (error !== null) return error
  const modes = all_modes(ctx.state)
  return ctx.reply(0, (w) => {
    w.u32(modes.length).pad(20)
    for (const mode of modes) write_mode_info(w, mode)
  })
}

const switch_mode = (ctx, r) => {
  const screen = r.u16()
  r.u16()
  const error = screen_error(ctx, screen)
  if (error !== null) return error
  return null
}

const set_client_version = (ctx, r) => {
  const major = r.u16()
  const minor = r.u16()
  ctx.client.vidmodeVersion = { major, minor }
  return null
}

const gamma_of = (state) => state.vidmodeGamma ?? (state.vidmodeGamma = {
  red: DEFAULT_GAMMA, green: DEFAULT_GAMMA, blue: DEFAULT_GAMMA,
})

const set_gamma = (ctx, r) => {
  const error = screen_error(ctx, read_screen(r))
  if (error !== null) return error
  const gamma = gamma_of(ctx.state)
  gamma.red = r.u32()
  gamma.green = r.u32()
  gamma.blue = r.u32()
  r.rest()
  return null
}

const get_gamma = (ctx, r) => {
  const error = screen_error(ctx, read_screen(r))
  if (error !== null) return error
  r.rest()
  const gamma = gamma_of(ctx.state)
  return ctx.reply(0, (w) => w.u32(gamma.red).u32(gamma.green).u32(gamma.blue).pad(12))
}

const get_permissions = (ctx, r) => {
  const error = screen_error(ctx, read_screen(r))
  if (error !== null) return error
  const write = ctx.client.transport !== 'tcp'
  const permissions = VIDMODE_PERMISSION.Read | (write ? VIDMODE_PERMISSION.Write : 0)
  return ctx.reply(0, (w) => w.u32(permissions).pad(20))
}
