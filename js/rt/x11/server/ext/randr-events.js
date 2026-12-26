// RANDR selection events and their delivery.
import { writer } from 'rt:x11/server/protocol/writer.js'
import { deliver_to_client } from 'rt:x11/server/events.js'
import {
  RANDR_CONNECTION,
  RANDR_EVENT,
  RANDR_NOTIFY,
  RANDR_NOTIFY_MASK,
  RANDR_ROTATION,
} from 'rt:x11/server/protocol/randr.js'
import {
  config_time,
  mode_of,
  output_active,
  output_of,
  outputs_of,
  rotation_of,
  touch_config,
} from './randr-outputs.js'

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

export const emit_screen_change = (state) => each_selected(state, RANDR_NOTIFY_MASK.ScreenChange,
  (w, client, base, window) => {
    w.u8(base + RANDR_EVENT.ScreenChangeNotify).u8(RANDR_ROTATION.Rotate0).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(config_time(state)).u32(state.screen.root).u32(window)
    w.u16(0).u16(0)
    w.u16(state.screen.width).u16(state.screen.height).u16(state.screen.mmWidth).u16(state.screen.mmHeight)
  })

export const emit_crtc_change = (state, output, crtcId = null) => each_selected(state, RANDR_NOTIFY_MASK.CrtcChange,
  (w, client, base, window) => {
    const id = crtcId ?? output?.crtc ?? 0
    const active = output !== null && output !== undefined && output_active(output) && (output.crtc ?? 0) === id
    const mode = active ? mode_of(state, output) : null
    const rotation = active ? rotation_of(output) : RANDR_ROTATION.Rotate0
    const x = active ? output.x ?? 0 : 0
    const y = active ? output.y ?? 0 : 0
    const width = active && mode !== null ? output.width ?? 0 : 0
    const height = active && mode !== null ? output.height ?? 0 : 0
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.CrtcChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(window).u32(id).u32(mode?.id ?? 0)
    w.u16(rotation).u16(0)
    w.i16(x).i16(y).u16(width).u16(height)
  })

export const emit_output_change = (state, output) => {
  if (output === null || output === undefined) return null
  const mode = mode_of(state, output)
  const connection = output.connected === false ? RANDR_CONNECTION.Disconnected : RANDR_CONNECTION.Connected
  const crtc = output_active(output) ? output.crtc : 0
  return each_selected(state, RANDR_NOTIFY_MASK.OutputChange,
    (w, client, base, window) => {
      w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.OutputChange).u16(client.sequence & 0xffff)
      w.u32(state.time).u32(config_time(state)).u32(window).u32(output.id).u32(crtc).u32(mode?.id ?? 0)
      w.u16(rotation_of(output)).u8(connection).u8(0)
    })
}

export const emit_resource_change = (state) => each_selected(state, RANDR_NOTIFY_MASK.ResourceChange,
  (w, client, base, window) => {
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.ResourceChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(window).pad(20)
  })

const resolve_entry = (state, entry) => {
  if (typeof entry === 'number') {
    return output_of(state, entry) ?? { id: entry, crtc: 0, connected: false, active: false, mode: null }
  }
  return entry
}

const removed_entry = (state, entry) => {
  const output = resolve_entry(state, entry)
  return { ...output, connected: false, active: false, crtc: output.crtc ?? 0 }
}

const change_entries = (state, changes) => {
  if (changes === null || changes === undefined) return []
  if (Array.isArray(changes)) return changes.map((entry) => resolve_entry(state, entry))
  if (typeof changes === 'object' && changes.id !== undefined) return [resolve_entry(state, changes)]
  return [
    ...(changes.added ?? []).map((entry) => resolve_entry(state, entry)),
    ...(changes.removed ?? []).map((entry) => removed_entry(state, entry)),
    ...(changes.changed ?? []).map((entry) => resolve_entry(state, entry)),
    ...(changes.outputs ?? []).map((entry) => resolve_entry(state, entry)),
  ]
}

export const notify_hotplug = (state, changes = null) => {
  touch_config(state)
  const changed = change_entries(state, changes)
  const outputs = changed.length > 0 ? changed : outputs_of(state)
  for (const output of outputs) emit_output_change(state, output)
  for (const output of outputs) {
    const crtc = output?.crtc ?? output?.drmCrtcId ?? 0
    if (crtc > 0) emit_crtc_change(state, output, crtc)
  }
  emit_resource_change(state)
  emit_screen_change(state)
  state.flushRequested = true
  return null
}

export const notify_screen_change = (state, changes = null) => notify_hotplug(state, changes)
