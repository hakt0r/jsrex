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
import { mode_of } from './randr-outputs.js'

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
    w.u32(state.time).u32(state.time).u32(state.screen.root).u32(window)
    w.u16(0)
    w.u16(state.screen.width).u16(state.screen.height).u16(state.screen.mmWidth).u16(state.screen.mmHeight)
    w.pad(2)
  })

export const emit_crtc_change = (state, output) => each_selected(state, RANDR_NOTIFY_MASK.CrtcChange,
  (w, client, base, window) => {
    const mode = mode_of(state, output)
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.CrtcChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(window).u32(output.crtc).u32(mode?.id ?? 0)
    w.u16(RANDR_ROTATION.Rotate0).u16(0)
    w.i16(output.x ?? 0).i16(output.y ?? 0).u16(mode === null ? 0 : output.width).u16(mode === null ? 0 : output.height)
  })

export const emit_output_change = (state, output) => each_selected(state, RANDR_NOTIFY_MASK.OutputChange,
  (w, client, base, window) => {
    const mode = mode_of(state, output)
    const connection = output.connected === false ? RANDR_CONNECTION.Disconnected : RANDR_CONNECTION.Connected
    w.u8(base + RANDR_EVENT.Notify).u8(RANDR_NOTIFY.OutputChange).u16(client.sequence & 0xffff)
    w.u32(state.time).u32(state.time).u32(window).u32(output.id).u32(output.crtc).u32(mode?.id ?? 0)
    w.u16(RANDR_ROTATION.Rotate0).u8(connection).u8(0)
  })


export const notify_screen_change = (state) => emit_screen_change(state)
