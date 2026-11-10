// RANDR 1.6 — screen resources, outputs, crtcs and monitors.

import { writer } from 'rt:x11/server/protocol/writer.js'
import { deliver_to_client } from 'rt:x11/server/events.js'
import {
  RANDR,
  RANDR_CONNECTION,
  RANDR_ERROR,
  RANDR_EVENT,
  RANDR_NOTIFY,
  RANDR_NOTIFY_MASK,
  RANDR_ROTATION,
  RANDR_SET_CONFIG,
} from 'rt:x11/server/protocol/randr.js'
import { crtcs_of, mode_ids_of, mode_of, modes_of, outputs_of } from './randr-outputs.js'

const PROVIDER_ID = 1
const PROVIDER_NAME = 'modesetting'
const RANDR_FAILED = RANDR_SET_CONFIG.Failed

export const extension = {
  name: 'RANDR',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case RANDR.QueryVersion: return query_version(ctx, r)
      case RANDR.OldGetScreenInfo: return screen_info(ctx, r)
      case RANDR.SetScreenConfig: return set_screen_config(ctx, r)
      case RANDR.OldScreenChangeSelectInput: return select_input(ctx, r)
      case RANDR.SelectInput: return select_input(ctx, r)
      case RANDR.GetScreenInfo: return screen_info(ctx, r)
      case RANDR.GetScreenSizeRange: return screen_size_range(ctx, r)
      case RANDR.SetScreenSize: return set_screen_size(ctx, r)
      case RANDR.GetScreenResources: return screen_resources(ctx, r)
      case RANDR.GetOutputInfo: return output_info(ctx, r)
      case RANDR.ListOutputProperties: return list_output_properties(ctx, r)
      case RANDR.QueryOutputProperty: return query_output_property(ctx, r)
      case RANDR.ConfigureOutputProperty: return null
      case RANDR.ChangeOutputProperty: return null
      case RANDR.DeleteOutputProperty: return null
      case RANDR.GetOutputProperty: return get_output_property(ctx, r)
      case RANDR.GetCrtcInfo: return crtc_info(ctx, r)
      case RANDR.SetCrtcConfig: return set_crtc_config(ctx, r)
      case RANDR.GetCrtcGammaSize: return ctx.reply(0, (w) => w.u16(256).pad(2))
      case RANDR.GetCrtcGamma: return crtc_gamma(ctx, r)
      case RANDR.SetCrtcGamma: return set_crtc_gamma(ctx, r)
      case RANDR.GetCrtcTransform: return get_crtc_transform(ctx, r)
      case RANDR.GetPanning: return get_panning(ctx, r)
      case RANDR.GetScreenResourcesCurrent: return screen_resources(ctx, r)
      case RANDR.SetOutputPrimary: return set_output_primary(ctx, r)
      case RANDR.GetOutputPrimary: return get_output_primary(ctx, r)
      case RANDR.GetProviders: return providers(ctx)
      case RANDR.GetProviderInfo: return provider_info(ctx, r)
      case RANDR.GetMonitors: return monitors(ctx, r)
      default: return ctx.bad()
    }
  },
}

const query_version = (ctx, r) => {
  const client_major = r.u32()
  const client_minor = r.u32()
  const [major, minor] = ctx.extension.version
  const version = client_major === major ? [major, Math.min(client_minor, minor)] : (client_major < major ? [client_major, 0] : [major, minor])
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

const names_bytes = (modes) => modes.reduce((sum, mode) => sum + mode.name.length + ((4 - mode.name.length % 4) % 4), 0)

const screen_resources_reply = (ctx) => {
  const state = ctx.state
  const outputs = outputs_of(state)
  const crtcs = crtcs_of(state)
  const modes = modes_of(state)
  return ctx.reply(0, (w) => {
    w.u32(state.time).u32(state.time)
    w.u16(crtcs.length).u16(outputs.length).u16(modes.length).u16(names_bytes(modes)).pad(8)
    for (const crtc of crtcs) w.u32(crtc)
    for (const output of outputs) w.u32(output.id)
    for (const mode of modes) write_mode(w, mode)
    for (const mode of modes) { w.string8(mode.name); w.align() }
  })
}

// Reading the connector table is the client's request, not a rescan: a hotplug
// re-read is I/O and belongs to the server loop, never to reply ordering.
const screen_resources = (ctx, r) => {
  r.u32()
  return screen_resources_reply(ctx)
}

export const notify_screen_change = (state) => emit_screen_change(state)

const output_info = (ctx, r) => {
  const id = r.u32()
  r.u32()
  const output = outputs_of(ctx.state).find((candidate) => candidate.id === id)
  const connected = output !== undefined && output.connected !== false
  const status = connected ? RANDR_CONNECTION.Connected : RANDR_CONNECTION.Disconnected
  const name = output?.name ?? ''
  const crtcs = connected && output.crtc > 0 ? [output.crtc] : []
  const modes = connected ? mode_ids_of(ctx.state, output) : []
  return ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u32(output?.crtc ?? 0).u32(output?.mmWidth ?? 0).u32(output?.mmHeight ?? 0)
    w.u8(status).u8(0)
    w.u16(crtcs.length).u16(modes.length).u16(0).u16(0).u16(name.length)
    for (const crtc of crtcs) w.u32(crtc)
    for (const mode of modes) w.u32(mode)
    w.string8(name)
  })
}

const output_of = (state, id) => outputs_of(state).find((output) => output.id === id) ?? null

const list_output_properties = (ctx, r) => {
  const output = output_of(ctx.state, r.u32())
  const properties = output?.properties ?? []
  return ctx.reply(0, (w) => {
    w.u16(properties.length).pad(22)
    for (const atom of properties) w.u32(atom)
  })
}

const query_output_property = (ctx, r) => {
  const output = output_of(ctx.state, r.u32())
  r.u32()
  return ctx.reply(output === null ? 0 : 1, (w) => {
    w.u8(0).pad(3)
    w.u32(0).pad(16)
  })
}

const get_output_property = (ctx, r) => {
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

const crtc_info = (ctx, r) => {
  const id = r.u32()
  r.u32()
  const outputs = outputs_of(ctx.state)
  const output = outputs.find((candidate) => candidate.crtc === id && candidate.active !== false) ??
    outputs.find((candidate) => candidate.crtc === id)
  const mode = output === undefined ? null : mode_of(ctx.state, output)
  const status = output === undefined ? RANDR_SET_CONFIG.Failed : RANDR_SET_CONFIG.Success
  const width = mode === null ? 0 : output.width
  const height = mode === null ? 0 : output.height
  return ctx.reply(status, (w) => {
    w.u32(ctx.state.time)
    w.i16(output?.x ?? 0).i16(output?.y ?? 0).u16(width).u16(height)
    w.u32(mode?.id ?? 0)
    w.u16(RANDR_ROTATION.Rotate0).u16(RANDR_ROTATION.Rotate0)
    w.u16(output === undefined ? 0 : 1).u16(output === undefined ? 0 : 1)
    if (output !== undefined) { w.u32(output.id); w.u32(output.id) }
  })
}

const randr_base = (state) => state.byName?.get('RANDR')?.firstEvent ?? 0

const selection_of = (state, client) => state.randrSelections?.get(client.id) ??
  (state.randrSelection?.client === client.id ? state.randrSelection : null)

const each_selected = (state, mask, build) => {
  const base = randr_base(state)
  for (const client of state.clients ?? []) {
    if (client.closed === true) continue
    const selection = selection_of(state, client)
    if (selection === null || (selection.mask & mask) === 0) continue
    const w = writer({ little: client.little, size: 32 })
    build(w, client, base, selection.window)
    deliver_to_client(client, w.finish())
  }
  return null
}

const emit_screen_change = (state) => each_selected(state, RANDR_NOTIFY_MASK.ScreenChange,
  (w, client, base, window) => {
    w.u8(base + RANDR_EVENT.ScreenChangeNotify).u8(RANDR_ROTATION.Rotate0).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(state.time).u32(state.screen.root).u32(window)
    w.u16(0)
    w.u16(state.screen.width).u16(state.screen.height).u16(state.screen.mmWidth).u16(state.screen.mmHeight)
    w.pad(2)
  })

const emit_crtc_change = (state, output) => each_selected(state, RANDR_NOTIFY_MASK.CrtcChange,
  (w, client, base, window) => {
    const mode = mode_of(state, output)
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.CrtcChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(window).u32(output.crtc).u32(mode?.id ?? 0)
    w.u16(RANDR_ROTATION.Rotate0).u16(0)
    w.i16(output.x ?? 0).i16(output.y ?? 0).u16(mode === null ? 0 : output.width).u16(mode === null ? 0 : output.height)
  })

const emit_output_change = (state, output) => each_selected(state, RANDR_NOTIFY_MASK.OutputChange,
  (w, client, base, window) => {
    const mode = mode_of(state, output)
    const connection = output.connected === false ? RANDR_CONNECTION.Disconnected : RANDR_CONNECTION.Connected
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.OutputChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(state.time).u32(window).u32(output.id).u32(output.crtc).u32(mode?.id ?? 0)
    w.u16(RANDR_ROTATION.Rotate0).u8(connection).u8(0)
  })

const change_reply = (ctx, status) => {
  deliver_to_client(ctx.client, ctx.reply(status, (w) => w.u32(ctx.state.time)))
  return null
}

const change_done = (ctx, request, outcome) => {
  const ok = outcome !== null && outcome !== undefined && outcome.ok === true
  if (!ok) return change_reply(ctx, outcome?.status ?? RANDR_FAILED)
  const output = outputs_of(ctx.state).find((candidate) => candidate.id === request.outputId)
  if (output !== undefined) {
    emit_crtc_change(ctx.state, output)
    emit_output_change(ctx.state, output)
  }
  emit_screen_change(ctx.state)
  ctx.state.flushRequested = true
  return change_reply(ctx, RANDR_SET_CONFIG.Success)
}

const apply_change = (ctx, request) => {
  const hook = ctx.state.hooks.ext?.randr?.configure
  if (hook === undefined) return change_reply(ctx, RANDR_FAILED)
  const outcome = hook(ctx.state, request)
  if (outcome !== null && typeof outcome?.then === 'function') {
    outcome.then((result) => change_done(ctx, request, result), () => change_done(ctx, request, null))
    return null
  }
  return change_done(ctx, request, outcome)
}

const set_crtc_config = (ctx, r) => {
  const crtc = r.u32()
  r.u32()
  r.u32()
  const x = r.i16()
  const y = r.i16()
  const modeId = r.u32()
  r.u16()
  r.skip(2)
  const count = Math.floor(r.remaining / 4)
  const outputIds = []
  for (let index = 0; index < count; index++) outputIds.push(r.u32())
  const outputs = outputs_of(ctx.state)
  const target = outputIds.length > 0
    ? outputs.find((candidate) => candidate.id === outputIds[0])
    : outputs.find((candidate) => candidate.crtc === crtc)
  if (target === undefined) {
    return outputIds.length > 0
      ? ctx.error(RANDR_ERROR.BadRROutput, outputIds[0])
      : ctx.error(RANDR_ERROR.BadRRCrtc, crtc)
  }
  const modes = modes_of(ctx.state)
  const mode = modeId === 0 ? null : modes.find((candidate) => candidate.id === modeId) ?? null
  if (modeId !== 0 && mode === null) return ctx.error(RANDR_ERROR.BadRRMode, modeId)
  ctx.state.randrCrtcs ??= new Map()
  ctx.state.randrCrtcs.set(crtc, { x, y, mode: modeId, outputs: outputIds, rotation: 0 })
  return apply_change(ctx, {
    crtc,
    x,
    y,
    outputId: target.id,
    mode,
    off: modeId === 0 && outputIds.length === 0,
    primary: false,
  })
}

const crtc_gamma = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => {
    w.u16(256).pad(22)
    for (let i = 0; i < 768; i++) w.u16(0)
  })
}

const get_crtc_transform = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => w.pad(88))
}

const get_panning = (ctx, r) => {
  const id = r.u32()
  const output = outputs_of(ctx.state).find((candidate) => candidate.crtc === id)
  return ctx.reply(RANDR_SET_CONFIG.Success, (w) => {
    w.u32(ctx.state.time)
    w.u16(0).u16(0).u16(output?.width ?? 0).u16(output?.height ?? 0)
    w.u16(0).u16(0).u16(0).u16(0)
    w.i16(0).i16(0).i16(0).i16(0)
  })
}

const set_crtc_gamma = (_ctx, r) => {
  r.u32()
  r.u16()
  r.skip(2)
  r.rest()
  return null
}

const set_output_primary = (ctx, r) => {
  r.u32()
  const id = r.u32()
  const known = id === 0 || outputs_of(ctx.state).some((output) => output.id === id)
  if (!known) return ctx.error(RANDR_ERROR.BadRROutput, id)
  ctx.state.randrPrimary = id
  emit_screen_change(ctx.state)
  return null
}

const get_output_primary = (ctx, r) => {
  r.u32()
  const output = outputs_of(ctx.state).find((candidate) => candidate.primary)
  return ctx.reply(0, (w) => w.u32(ctx.state.randrPrimary ?? output?.id ?? 0))
}

// We drive KMS directly, so the provider is the modesetting one. mpv and
// modern toolkits enable XPresent only when a provider name matches a known
// Mesa driver, which is what makes Direct Present reach PresentPixmap.
const providers = (ctx) =>
  ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u16(1).u16(0).pad(16).u32(PROVIDER_ID)
  })

const provider_info = (ctx, r) => {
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

const monitors = (ctx, r) => {
  r.u32()
  r.u8()
  r.skip(3)
  const known = outputs_of(ctx.state)
  const active = known.filter((output) => output.active === true)
  const outputs = active.length > 0 ? active : known
  const width = outputs.reduce((max, output) => Math.max(max, output.width ?? 0), 0)
  const height = outputs.reduce((max, output) => Math.max(max, output.height ?? 0), 0)
  return ctx.reply(0, (w) => {
    w.u32(ctx.state.time).u32(1).u32(outputs.length).pad(12)
    w.u32(ctx.atom('default'))
    w.u8(1).u8(1).u16(outputs.length)
    w.i16(0).i16(0).u16(width).u16(height)
    w.u32(ctx.state.screen.mmWidth).u32(ctx.state.screen.mmHeight)
    for (const output of outputs) w.u32(output.id)
  })
}

const screen_size_range = (ctx) =>
  ctx.reply(0, (w) => w.u16(1).u16(1).u16(ctx.state.screen.width).u16(ctx.state.screen.height))

// The screen size follows the driven mode; a client-set size would desynchronise
// the compositor from the CRTC. Consume the request and report the live size.
const set_screen_size = (_ctx, r) => {
  r.u32()
  r.u16()
  r.u16()
  r.u32()
  r.u32()
  return null
}

const select_input = (ctx, r) => {
  const window = r.u32()
  const mask = r.u16()
  r.skip(2)
  ctx.state.randrSelections ??= new Map()
  ctx.state.randrSelections.set(ctx.client.id, { client: ctx.client.id, window, mask })
  ctx.state.randrSelection = { client: ctx.client.id, window, mask }
  return null
}

const set_screen_config = (ctx, r) => {
  r.u32()
  r.u32()
  r.u32()
  r.u16()
  r.u16()
  r.u16()
  r.skip(2)
  return ctx.reply(RANDR_SET_CONFIG.Success, (w) => w.u32(ctx.state.time))
}

const screen_info = (ctx, r) => {
  r.u32()
  const outputs = outputs_of(ctx.state)
  const output = outputs.find((candidate) => candidate.active === true) ?? outputs[0]
  return ctx.reply(RANDR_ROTATION.Rotate0, (w) => {
    w.u32(ctx.state.screen.root).u32(ctx.state.time).u32(ctx.state.time)
    w.u16(1).u16(0).u16(RANDR_ROTATION.Rotate0).u16(0).u16(0).pad(2)
    w.u16(output?.width ?? 0).u16(output?.height ?? 0)
    w.u16(output?.mmWidth ?? 0).u16(output?.mmHeight ?? 0)
  })
}
