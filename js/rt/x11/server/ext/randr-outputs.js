// RANDR — the output table a consumer publishes, mapped into logical space.
// hooks.ext.randr.outputs(state) records: id, name, crtc, drmCrtcId, possibleCrtcs,
// x, y, width, height, mmWidth, mmHeight, connected, active, primary, mode, modes.

import { RANDR_ROTATION } from 'rt:x11/server/protocol/randr.js'

const MODE_ID_BASE = 0x100
const FALLBACK_REFRESH = 60
const FALLBACK_HBLANK = 160
const FALLBACK_VBLANK = 40
const ROTATION_MASK = 0x3f

const DEFAULT_OUTPUTS = (state) => [{
  name: 'default',
  id: 1,
  crtc: 0,
  width: state.screen.width,
  height: state.screen.height,
  x: 0,
  y: 0,
  mmWidth: state.screen.mmWidth,
  mmHeight: state.screen.mmHeight,
  connected: true,
  primary: true,
  mode: `${state.screen.width}x${state.screen.height}`,
}]

export const behind_outputs = (state) => state.hooks.ext?.randr?.outputs?.(state) ?? DEFAULT_OUTPUTS(state)

const logical_output = (state, output) => {
  const view = state.view
  if (view?.active !== true) return output
  const origin = view.toLogical(output.x ?? 0, output.y ?? 0)
  const size = view.toLogical(output.width ?? 0, output.height ?? 0)
  return { ...output, x: origin.x, y: origin.y, width: size.x, height: size.y }
}

const with_primary = (state, outputs) => {
  const primary = state.randrPrimary
  if (primary === undefined || primary === null) return outputs
  return outputs.map((output) => ({ ...output, primary: output.id === primary }))
}

export const outputs_of = (state) =>
  with_primary(state, behind_outputs(state).map((output) => logical_output(state, output)))

export const output_of = (state, id) => outputs_of(state).find((output) => output.id === id) ?? null

export const output_active = (output) =>
  output !== null && output !== undefined && output.connected !== false &&
  output.active !== false && (output.crtc ?? 0) > 0

export const active_outputs_of = (state) => outputs_of(state).filter(output_active)

const crtc_list = (raw) => {
  if (Array.isArray(raw)) return raw.filter((id) => Number.isInteger(id) && id > 0)
  if (raw instanceof Set) return [...raw].filter((id) => Number.isInteger(id) && id > 0)
  return []
}

export const possible_crtcs_of = (output) => {
  if (output === null || output === undefined) return []
  const declared = crtc_list(output.possibleCrtcs ?? output.crtcs)
  const assigned = (output.crtc ?? 0) > 0 ? [output.crtc] : []
  return [...new Set([...declared, ...assigned])]
}

export const crtcs_of = (state) => {
  const ids = []
  const seen = new Set()
  const add = (id) => {
    if (!Number.isInteger(id) || id <= 0 || seen.has(id)) return
    seen.add(id)
    ids.push(id)
  }
  for (const output of outputs_of(state)) {
    add(output.crtc)
    for (const crtc of possible_crtcs_of(output)) add(crtc)
  }
  for (const crtc of state.randrCrtcs?.keys?.() ?? []) add(crtc)
  return ids
}

export const crtc_exists = (state, crtc) => crtc > 0 && crtcs_of(state).includes(crtc)

export const config_time = (state) => state.randrConfigTime ?? state.time

export const touch_config = (state) => {
  state.randrConfigTime = state.time
  return state.randrConfigTime
}

export const rotation_of = (output) => {
  const value = ((output?.rotation ?? RANDR_ROTATION.Rotate0) | (output?.reflect ?? 0)) & ROTATION_MASK
  return value || RANDR_ROTATION.Rotate0
}

export const possible_rotations_of = (output) =>
  output?.possibleRotations ?? output?.rotations ?? RANDR_ROTATION.Rotate0

const descriptor_of = (output) => (typeof output?.mode === 'object' ? output.mode : null)

const mode_name = (output) => {
  const raw = output?.mode
  if (typeof raw === 'string') return raw
  if (typeof raw?.name === 'string' && raw.name.length > 0) return raw.name
  return `${output.width}x${output.height}`
}

const same_raw = (left, right) => {
  if (left === right) return true
  if (left === null || left === undefined || right === null || right === undefined) return false
  if (typeof left === 'string' || typeof right === 'string') return left === right
  return left.name === right.name && left.clock === right.clock &&
    left.hdisplay === right.hdisplay && left.vdisplay === right.vdisplay &&
    left.vrefresh === right.vrefresh
}

const has_timing = (raw) => raw !== null && raw !== undefined &&
  (raw.clock !== undefined || raw.hdisplay !== undefined || raw.vtotal !== undefined)

const raw_modes = (output) => {
  if (output?.connected === false) return []
  if (Array.isArray(output.modes) && output.modes.length > 0) {
    const current = descriptor_of(output)
    if (has_timing(current) && !output.modes.some((raw) => same_raw(raw, current))) {
      return [...output.modes, current]
    }
    return output.modes
  }
  if ((output?.width ?? 0) > 0 && (output?.height ?? 0) > 0) return [descriptor_of(output)]
  return []
}

const raw_name = (output, raw) => {
  if (typeof raw === 'string' && raw.length > 0) return raw
  if (raw === null || raw === undefined) return mode_name(output)
  if (typeof raw.name === 'string' && raw.name.length > 0) return raw.name
  const width = raw.hdisplay > 0 ? raw.hdisplay : output.width
  const height = raw.vdisplay > 0 ? raw.vdisplay : output.height
  return `${width}x${height}`
}

const clock_of = (raw, htotal, vtotal, refresh) => {
  if (!(raw?.clock > 0)) return htotal * vtotal * refresh
  return raw.id !== undefined ? raw.clock : raw.clock * 1000
}

const timing_of = (raw, width, height, refresh) => {
  const htotal = raw?.htotal > 0 ? raw.htotal : width + FALLBACK_HBLANK
  const vtotal = raw?.vtotal > 0 ? raw.vtotal : height + FALLBACK_VBLANK
  return {
    clock: clock_of(raw, htotal, vtotal, refresh),
    hdisplay: raw?.hdisplay > 0 ? raw.hdisplay : width,
    hsyncStart: raw?.hsyncStart > 0 ? raw.hsyncStart : width + 8,
    hsyncEnd: raw?.hsyncEnd > 0 ? raw.hsyncEnd : width + 16,
    htotal,
    hskew: raw?.hskew ?? 0,
    vdisplay: raw?.vdisplay > 0 ? raw.vdisplay : height,
    vsyncStart: raw?.vsyncStart > 0 ? raw.vsyncStart : height + 1,
    vsyncEnd: raw?.vsyncEnd > 0 ? raw.vsyncEnd : height + 4,
    vtotal,
  }
}

const logical_timing = (state, timing) => {
  const view = state.view
  if (view?.active !== true) return timing
  const horizontal = view.toLogical(timing.hdisplay, timing.hsyncStart)
  const horizontal_end = view.toLogical(timing.hsyncEnd, timing.htotal)
  const vertical = view.toLogical(timing.vdisplay, timing.vsyncStart)
  const vertical_end = view.toLogical(timing.vsyncEnd, timing.vtotal)
  return {
    ...timing,
    hdisplay: horizontal.x, hsyncStart: horizontal.y, hsyncEnd: horizontal_end.x, htotal: horizontal_end.y,
    vdisplay: vertical.x, vsyncStart: vertical.y, vsyncEnd: vertical_end.x, vtotal: vertical_end.y,
  }
}

const mode_size = (state, output, raw) => {
  if (state.view?.active === true) return { width: output.width, height: output.height }
  return {
    width: raw?.hdisplay > 0 ? raw.hdisplay : output.width,
    height: raw?.vdisplay > 0 ? raw.vdisplay : output.height,
  }
}

const mode_key = (mode) => [
  mode.name, mode.width, mode.height, mode.clock,
  mode.hsyncStart, mode.hsyncEnd, mode.htotal, mode.hskew,
  mode.vsyncStart, mode.vsyncEnd, mode.vtotal,
].join(':')

const mode_id = (state, key) => {
  state.randrModeIds ??= new Map()
  state.randrModeCount ??= MODE_ID_BASE
  const known = state.randrModeIds.get(key)
  if (known !== undefined) return known
  const id = state.randrModeCount
  state.randrModeCount += 1
  state.randrModeIds.set(key, id)
  return id
}

const entry_for_raw = (state, output, raw) => {
  const name = raw_name(output, raw)
  const { width, height } = mode_size(state, output, raw)
  if (!(width > 0) || !(height > 0)) return null
  const refresh = raw?.vrefresh > 0 ? raw.vrefresh : FALLBACK_REFRESH
  const timing = logical_timing(state, timing_of(raw, width, height, refresh))
  const base = { name, width, height, ...timing }
  const key = mode_key(base)
  return { key, mode: { id: mode_id(state, key), ...base } }
}

const entries_of = (state, output) => {
  const entries = []
  for (const raw of raw_modes(output)) {
    const entry = entry_for_raw(state, output, raw)
    if (entry !== null) entries.push(entry)
  }
  return entries
}

export const modes_of = (state) => {
  const modes = []
  const seen = new Set()
  for (const output of outputs_of(state)) {
    for (const entry of entries_of(state, output)) {
      if (seen.has(entry.key)) continue
      seen.add(entry.key)
      modes.push(entry.mode)
    }
  }
  return modes
}

export const mode_ids_of = (state, output) => {
  if (output === null || output === undefined || output.connected === false) return []
  const seen = new Set()
  const ids = []
  for (const entry of entries_of(state, output)) {
    if (seen.has(entry.key)) continue
    seen.add(entry.key)
    ids.push(entry.mode.id)
  }
  return ids
}

export const mode_of = (state, output) => {
  if (output === null || output === undefined || output.connected === false) return null
  if (output.active === false) return null
  if (output.selectedMode > 0) {
    const selected = modes_of(state).find((mode) => mode.id === output.selectedMode)
    if (selected !== undefined) return selected
  }
  const raw = descriptor_of(output)
  if (raw !== null && typeof raw.id === 'number') {
    const known = modes_of(state).find((mode) => mode.id === raw.id)
    if (known !== undefined) return known
  }
  const entries = entries_of(state, output)
  if (raw !== null) {
    const direct = entry_for_raw(state, output, raw)
    const known = direct !== null ? modes_of(state).find((mode) => mode.id === direct.mode.id) : undefined
    if (known !== undefined) return known
    const name = raw_name(output, raw)
    const width = raw.hdisplay > 0 ? raw.hdisplay : raw.width > 0 ? raw.width : output.width
    const height = raw.vdisplay > 0 ? raw.vdisplay : raw.height > 0 ? raw.height : output.height
    const match = entries.find((entry) =>
      entry.mode.name === name && entry.mode.width === width && entry.mode.height === height)
    if (match !== undefined) return match.mode
    if (direct !== null) return direct.mode
  }
  const name = mode_name(output)
  return entries.find((entry) => entry.mode.name === name)?.mode ?? null
}
