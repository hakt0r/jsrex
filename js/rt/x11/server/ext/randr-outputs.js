// RANDR — the output table a consumer publishes, mapped into logical space.

const MODE_ID_BASE = 0x100
const FALLBACK_REFRESH = 60
const FALLBACK_HBLANK = 160
const FALLBACK_VBLANK = 40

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

export const crtcs_of = (state) => {
  const outputs = outputs_of(state)
  const active = outputs.filter((output) => output.crtc > 0).map((output) => output.crtc)
  return active.length > 0 ? [...new Set(active)] : [...new Set(outputs.map((output) => output.crtc))]
}

const descriptor_of = (output) => (typeof output?.mode === 'object' ? output.mode : null)

const mode_name = (output) => {
  const raw = output?.mode
  if (typeof raw === 'string') return raw
  if (typeof raw?.name === 'string' && raw.name.length > 0) return raw.name
  return `${output.width}x${output.height}`
}

const raw_modes = (output) => {
  if (output?.connected === false) return []
  if (Array.isArray(output.modes) && output.modes.length > 0) return output.modes
  if ((output?.width ?? 0) > 0 && (output?.height ?? 0) > 0) return [descriptor_of(output)]
  return []
}

const raw_name = (output, raw) => {
  if (raw === null || raw === undefined) return mode_name(output)
  if (typeof raw.name === 'string' && raw.name.length > 0) return raw.name
  const width = raw.hdisplay > 0 ? raw.hdisplay : output.width
  const height = raw.vdisplay > 0 ? raw.vdisplay : output.height
  return `${width}x${height}`
}

const timing_of = (raw, width, height, refresh) => {
  const htotal = raw?.htotal > 0 ? raw.htotal : width + FALLBACK_HBLANK
  const vtotal = raw?.vtotal > 0 ? raw.vtotal : height + FALLBACK_VBLANK
  return {
    clock: raw?.clock > 0 ? raw.clock * 1000 : htotal * vtotal * refresh,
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

const mode_id = (state, name) => {
  state.randrModeIds ??= new Map()
  state.randrModeCount ??= MODE_ID_BASE
  const known = state.randrModeIds.get(name)
  if (known !== undefined) return known
  const id = state.randrModeCount
  state.randrModeCount += 1
  state.randrModeIds.set(name, id)
  return id
}

export const modes_of = (state) => {
  const modes = []
  const seen = new Set()
  for (const output of outputs_of(state)) {
    for (const raw of raw_modes(output)) {
      const name = raw_name(output, raw)
      if (seen.has(name)) continue
      const { width, height } = mode_size(state, output, raw)
      if (!(width > 0) || !(height > 0)) continue
      seen.add(name)
      const refresh = raw?.vrefresh > 0 ? raw.vrefresh : FALLBACK_REFRESH
      const timing = logical_timing(state, timing_of(raw, width, height, refresh))
      modes.push({ id: mode_id(state, name), name, width, height, ...timing })
    }
  }
  return modes
}

export const mode_ids_of = (state, output) => {
  if (output === null || output === undefined || output.connected === false) return []
  const wanted = new Set(raw_modes(output).map((raw) => raw_name(output, raw)))
  return modes_of(state).filter((mode) => wanted.has(mode.name)).map((mode) => mode.id)
}

export const mode_of = (state, output) => {
  if (output === null || output === undefined || output.connected === false) return null
  if (output.active === false) return null
  const modes = modes_of(state)
  if (output.selectedMode > 0) return modes.find((mode) => mode.id === output.selectedMode) ?? null
  const name = mode_name(output)
  return modes.find((mode) => mode.name === name) ?? null
}
