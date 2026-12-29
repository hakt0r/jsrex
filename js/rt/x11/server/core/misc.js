// core/misc — extension lookup, best-size, screen saver and client control.

import { CORE, ERROR, EVENT } from '../protocol/opcodes.js'
import { get_resource } from '../resources.js'
import { client_mask, deliver_to_client } from '../events.js'
import {
  change_active_pointer,
  grab_button,
  grab_key,
  grab_keyboard,
  grab_pointer,
  ungrab_button,
  ungrab_key,
  ungrab_keyboard,
  ungrab_pointer,
} from '../grabs.js'

const input = (state) => state.hooks.input
import { read_string } from './helpers.js'
import { client_pointer_master } from '../input/masters.js'

const query_extension = (ctx) => {
  const r = ctx.req.r
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  const entry = ctx.state.byName?.get(name) ?? null
  return ctx.reply(0, (w) => {
    w.u8(entry === null ? 0 : 1)
    w.u8(entry?.major ?? 0)
    w.u8(entry?.firstEvent ?? 0)
    w.u8(entry?.firstError ?? 0)
  })
}

const list_extensions = (ctx) => {
  const entries = [...(ctx.state.byMajor?.values() ?? [])].sort((a, b) => a.major - b.major)
  return ctx.reply(entries.length, (w) => {
    w.pad(24)
    for (const entry of entries) w.u8(entry.name.length).string8(entry.name)
  })
}

const query_best_size = (ctx) => {
  const r = ctx.req.r
  const drawableId = r.u32()
  const width = r.u16()
  const height = r.u16()
  if (ctx.res(drawableId, 'drawable') === null) return ctx.error(ERROR.Drawable, drawableId)
  return ctx.reply(0, (w) => w.u16(width).u16(height))
}

const screen_saver = (state) =>
  (state.screenSaver ??= { timeout: 0, interval: 0, preferBlanking: 2, allowExposures: 1 })

const set_screen_saver = (ctx) => {
  const r = ctx.req.r
  const saver = screen_saver(ctx.state)
  saver.timeout = r.i16()
  saver.interval = r.i16()
  saver.preferBlanking = r.u8()
  saver.allowExposures = r.u8()
  return null
}

const get_screen_saver = (ctx) => {
  const saver = screen_saver(ctx.state)
  return ctx.reply(0, (w) =>
    w.u16(saver.timeout).u16(saver.interval).u8(saver.preferBlanking).u8(saver.allowExposures))
}

const force_screen_saver = (ctx) => {
  ctx.state.screenSaverForced = ctx.req.data !== 0
  return null
}

const kill_client = (ctx) => {
  const { state } = ctx
  const resource = ctx.req.r.u32()
  const record = get_resource(state, resource)
  const target = state.clients.find((client) => client.id === resource || client.base === resource) ??
    state.clients.find((client) => client.id === record?.owner) ?? null
  if (target !== null) target.closed = true
  return null
}

const set_close_down_mode = (ctx) => {
  ctx.client.closeDownMode = ctx.req.data & 0xff
  return null
}

const no_operation = () => null

const grab_pointer_request = (ctx) => {
  const r = ctx.req.r
  const ownerEvents = ctx.req.data
  const window = r.u32()
  const eventMask = r.u16()
  const pointerMode = r.u8()
  const keyboardMode = r.u8()
  const confineTo = r.u32()
  const cursor = r.u32()
  const time = r.u32()
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  if (confineTo !== 0 && ctx.res(confineTo, 'window') === null) return ctx.error(ERROR.Window, confineTo)
  const master = client_pointer_master(ctx.state, ctx.client)
  const status = grab_pointer(ctx.state, {
    client: ctx.client, window, ownerEvents, eventMask, pointerMode, keyboardMode, confineTo, cursor, time,
  }, master)
  input(ctx.state).sync_pointer_cursor(ctx.state, null, master)
  return ctx.reply(status)
}

const ungrab_pointer_request = (ctx) => {
  const master = client_pointer_master(ctx.state, ctx.client)
  ungrab_pointer(ctx.state, { client: ctx.client, time: ctx.req.r.u32() }, master)
  input(ctx.state).sync_pointer_cursor(ctx.state, null, master)
  return null
}

const change_active_pointer_grab = (ctx) => {
  const r = ctx.req.r
  const cursor = r.u32()
  const time = r.u32()
  const eventMask = r.u16()
  r.pad(2)
  const master = client_pointer_master(ctx.state, ctx.client)
  change_active_pointer(ctx.state, { client: ctx.client, cursor, eventMask, time }, master)
  input(ctx.state).sync_pointer_cursor(ctx.state, null, master)
  return null
}

const grab_keyboard_request = (ctx) => {
  const r = ctx.req.r
  const ownerEvents = ctx.req.data
  const window = r.u32()
  const time = r.u32()
  const pointerMode = r.u8()
  const keyboardMode = r.u8()
  r.pad(2)
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  const status = grab_keyboard(ctx.state, { client: ctx.client, window, ownerEvents, pointerMode, keyboardMode, time })
  return ctx.reply(status)
}

const ungrab_keyboard_request = (ctx) => {
  ungrab_keyboard(ctx.state, { client: ctx.client, time: ctx.req.r.u32() })
  return null
}

const grab_key_request = (ctx) => {
  const r = ctx.req.r
  const ownerEvents = ctx.req.data
  const window = r.u32()
  const modifiers = r.u16()
  const code = r.u8()
  const pointerMode = r.u8()
  const keyboardMode = r.u8()
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  grab_key(ctx.state, { client: ctx.client, window, code, modifiers, ownerEvents, pointerMode, keyboardMode })
  return null
}

const ungrab_key_request = (ctx) => {
  const r = ctx.req.r
  const code = ctx.req.data
  const window = r.u32()
  const modifiers = r.u16()
  ungrab_key(ctx.state, { client: ctx.client, window, code, modifiers })
  return null
}

const grab_button_request = (ctx) => {
  const r = ctx.req.r
  const ownerEvents = ctx.req.data
  const window = r.u32()
  const eventMask = r.u16()
  const pointerMode = r.u8()
  const keyboardMode = r.u8()
  const confineTo = r.u32()
  const cursor = r.u32()
  const code = r.u8()
  r.u8()
  const modifiers = r.u16()
  if (ctx.res(window, 'window') === null) return ctx.error(ERROR.Window, window)
  grab_button(ctx.state, { client: ctx.client, window, code, modifiers, eventMask, pointerMode, keyboardMode, confineTo, cursor, ownerEvents })
  return null
}

const ungrab_button_request = (ctx) => {
  const r = ctx.req.r
  const code = ctx.req.data
  const window = r.u32()
  const modifiers = r.u16()
  ungrab_button(ctx.state, { client: ctx.client, window, code, modifiers })
  return null
}

const allow_events_request = (ctx) => {
  input(ctx.state).allow_events(ctx.state, ctx.client, ctx.req.data)
  return null
}

const selectors_of = (state, window, mask) =>
  state.clients.filter((client) => !client.closed && (client_mask(window, client) & mask) !== 0)

const owners_of = (state, window) =>
  state.clients.filter((client) => !client.closed && client.id === window.owner)

const addressed = (event, client) => {
  const bytes = new Uint8Array(32)
  bytes.set(event)
  const type = bytes[0] & 0x7f
  if (type === EVENT.KeymapNotify) return bytes
  bytes[0] = type | 0x80
  const view = new DataView(bytes.buffer)
  view.setUint16(2, client.sequence & 0xffff, client.little)
  return bytes
}

const send_event = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const destination = r.u32()
  const mask = r.u32()
  const window = ctx.res(destination, 'window')
  if (window === null) return ctx.error(ERROR.Window, destination)
  const event = r.rest().subarray(0, 32)
  const targets = mask === 0 ? owners_of(state, window) : selectors_of(state, window, mask)
  for (const client of targets) deliver_to_client(client, addressed(event, client))
  return null
}

export const MISC_HANDLERS = {
  [CORE.QueryExtension]: query_extension,
  [CORE.ListExtensions]: list_extensions,
  [CORE.QueryBestSize]: query_best_size,
  [CORE.SetScreenSaver]: set_screen_saver,
  [CORE.GetScreenSaver]: get_screen_saver,
  [CORE.ForceScreenSaver]: force_screen_saver,
  [CORE.KillClient]: kill_client,
  [CORE.SetCloseDownMode]: set_close_down_mode,
  [CORE.NoOperation]: no_operation,
  [CORE.ChangeSaveSet]: no_operation,
  [CORE.SendEvent]: send_event,
  [CORE.GrabServer]: no_operation,
  [CORE.UngrabServer]: no_operation,
  [CORE.GrabButton]: grab_button_request,
  [CORE.UngrabButton]: ungrab_button_request,
  [CORE.ChangeActivePointerGrab]: change_active_pointer_grab,
  [CORE.GrabKeyboard]: grab_keyboard_request,
  [CORE.UngrabKeyboard]: ungrab_keyboard_request,
  [CORE.GrabKey]: grab_key_request,
  [CORE.UngrabKey]: ungrab_key_request,
  [CORE.AllowEvents]: allow_events_request,
  [CORE.GrabPointer]: grab_pointer_request,
  [CORE.UngrabPointer]: ungrab_pointer_request,
}
