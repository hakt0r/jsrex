// core/input — pointer position, focus, motion history and keymap queries.

import { CORE, ERROR, EVENT, EVENT_MASK, FOCUS, NOTIFY_DETAIL, NOTIFY_MODE } from '../protocol/opcodes.js'
import { focus_event } from '../protocol/events.js'
import { deliver_masked } from '../events.js'
import { deliver_xi_focus } from '../ext/xinput-events.js'
import { absolute_position, child_at, is_viewable, root_of } from '../windows.js'
import {
  client_pointer_master, is_core_master, keyboard_of, masters_of, pointer_of, resolve_master,
} from '../input/masters.js'

const REVERT = Object.freeze({ None: 0, PointerRoot: 1, Parent: 2 })

const input = (state) => state.hooks.input

const query_pointer = (ctx) => {
  const { state } = ctx
  const id = ctx.req.r.u32()
  const window = ctx.res(id, 'window')
  if (window === null) return ctx.error(ERROR.Window, id)
  const root = root_of(state, window)
  const master = client_pointer_master(state, ctx.client)
  const pointer = pointer_of(state, master) ?? state.input.pointer
  const origin = absolute_position(state, window)
  const winX = pointer.x - origin.x
  const winY = pointer.y - origin.y
  return ctx.reply(1, (w) => {
    w.u32(root?.id ?? 0).u32(child_at(state, window, winX, winY))
    w.i16(pointer.x).i16(pointer.y).i16(winX).i16(winY)
    w.u16(input(state).state_mask(state, master)).pad(2)
  })
}

const get_motion_events = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const start = r.u32()
  const stop = r.u32()
  if (ctx.res(id, 'window') === null) return ctx.error(ERROR.Window, id)
  const history = state.motionHistory ?? []
  const events = history.filter((event) => event.time >= start && event.time <= stop)
  return ctx.reply(0, (w) => {
    w.u32(events.length).pad(20)
    for (const event of events) w.u32(event.time).i16(event.x).i16(event.y)
  })
}

const translate_coordinates = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const srcId = r.u32()
  const dstId = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const src = ctx.res(srcId, 'window')
  if (src === null) return ctx.error(ERROR.Window, srcId)
  const dst = ctx.res(dstId, 'window')
  if (dst === null) return ctx.error(ERROR.Window, dstId)
  const from = absolute_position(state, src)
  const to = absolute_position(state, dst)
  const x = from.x + srcX - to.x
  const y = from.y + srcY - to.y
  return ctx.reply(1, (w) => {
    w.u32(child_at(state, dst, x, y)).i16(x).i16(y)
  })
}

const logical_pointer = (state, master = null) => {
  const pointer = pointer_of(state, master) ?? state.input.pointer
  return state.view?.active === true ? state.view.toLogical(pointer.x, pointer.y) : { x: pointer.x, y: pointer.y }
}

const source_contains = (state, window, point, src) => {
  const origin = absolute_position(state, window)
  const width = src.width === 0 ? window.width - src.x : src.width
  const height = src.height === 0 ? window.height - src.y : src.height
  const left = origin.x + src.x
  const top = origin.y + src.y
  return point.x >= left && point.x < left + width && point.y >= top && point.y < top + height
}

export const resolve_warp = (state, { src, dst, src_x, src_y, src_width, src_height, dst_x, dst_y }, master = null) => {
  const point = logical_pointer(state, master)
  const source = { x: src_x, y: src_y, width: src_width, height: src_height }
  if (src !== null && !source_contains(state, src, point, source)) return null
  const base = dst === null ? point : absolute_position(state, dst)
  return { x: base.x + dst_x, y: base.y + dst_y }
}

const warp_pointer = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const srcId = r.u32()
  const dstId = r.u32()
  const srcX = r.i16()
  const srcY = r.i16()
  const srcWidth = r.u16()
  const srcHeight = r.u16()
  const dstX = r.i16()
  const dstY = r.i16()
  const src = srcId === 0 ? null : ctx.res(srcId, 'window')
  if (srcId !== 0 && src === null) return ctx.error(ERROR.Window, srcId)
  const dst = dstId === 0 ? null : ctx.res(dstId, 'window')
  if (dstId !== 0 && dst === null) return ctx.error(ERROR.Window, dstId)
  const master = client_pointer_master(state, ctx.client)
  const target = resolve_warp(state, {
    src, dst, src_x: srcX, src_y: srcY, src_width: srcWidth, src_height: srcHeight, dst_x: dstX, dst_y: dstY,
  }, master)
  if (target !== null) input(state).warp(state, target.x, target.y, master)
  return null
}

const focus_record = (state, id) => {
  if (id === FOCUS.None || id === FOCUS.PointerRoot) return null
  const record = state.resources.get(id)
  return record?.type === 'window' ? record : null
}

const parent_of = (state, window) =>
  window === null || window === undefined || window.parent === 0 ? null : state.resources.get(window.parent) ?? null

const is_ancestor = (state, ancestor, window) => {
  for (let current = parent_of(state, window); current !== null; current = parent_of(state, current)) {
    if (current === ancestor) return true
  }
  return false
}

const between_up = (state, child, ancestor) => {
  const path = []
  for (let current = parent_of(state, child); current !== null && current !== ancestor; current = parent_of(state, current)) {
    path.push(current)
  }
  return path
}

const between_down = (state, ancestor, child) => between_up(state, child, ancestor).reverse()

const common_ancestor = (state, left, right) => {
  const ancestors = new Set()
  for (let current = left; current !== null; current = parent_of(state, current)) ancestors.add(current)
  for (let current = right; current !== null; current = parent_of(state, current)) {
    if (ancestors.has(current)) return current
  }
  return null
}

const window_change = (state, from, to) => {
  const plan = []
  const add = (window, type, detail) => plan.push({ window, type, detail })
  if (is_ancestor(state, to, from)) {
    add(from, EVENT.FocusOut, NOTIFY_DETAIL.Ancestor)
    for (const window of between_up(state, from, to)) add(window, EVENT.FocusOut, NOTIFY_DETAIL.Virtual)
    add(to, EVENT.FocusIn, NOTIFY_DETAIL.Inferior)
  } else if (is_ancestor(state, from, to)) {
    add(from, EVENT.FocusOut, NOTIFY_DETAIL.Inferior)
    for (const window of between_down(state, from, to)) add(window, EVENT.FocusIn, NOTIFY_DETAIL.Virtual)
    add(to, EVENT.FocusIn, NOTIFY_DETAIL.Ancestor)
  } else {
    const common = common_ancestor(state, from, to)
    add(from, EVENT.FocusOut, NOTIFY_DETAIL.Nonlinear)
    for (const window of between_up(state, from, common)) add(window, EVENT.FocusOut, NOTIFY_DETAIL.NonlinearVirtual)
    for (const window of between_down(state, common, to)) add(window, EVENT.FocusIn, NOTIFY_DETAIL.NonlinearVirtual)
    add(to, EVENT.FocusIn, NOTIFY_DETAIL.Nonlinear)
  }
  return plan
}

const root_change = (state, from, to, root) => {
  const plan = []
  const add = (window, type, detail) => plan.push({ window, type, detail })
  if (focus_record(state, from) === null) {
    add(root, EVENT.FocusOut, from === FOCUS.None ? NOTIFY_DETAIL.None : NOTIFY_DETAIL.PointerRoot)
    if (focus_record(state, to) === null) {
      add(root, EVENT.FocusIn, to === FOCUS.None ? NOTIFY_DETAIL.None : NOTIFY_DETAIL.PointerRoot)
      return plan
    }
    const target = focus_record(state, to)
    if (target !== root) {
      add(root, EVENT.FocusIn, NOTIFY_DETAIL.NonlinearVirtual)
      for (const window of between_down(state, root, target)) add(window, EVENT.FocusIn, NOTIFY_DETAIL.NonlinearVirtual)
    }
    add(target, EVENT.FocusIn, NOTIFY_DETAIL.Nonlinear)
    return plan
  }
  const source = focus_record(state, from)
  add(source, EVENT.FocusOut, NOTIFY_DETAIL.Nonlinear)
  for (const window of between_up(state, source, null)) add(window, EVENT.FocusOut, NOTIFY_DETAIL.NonlinearVirtual)
  add(root, EVENT.FocusIn, to === FOCUS.None ? NOTIFY_DETAIL.None : NOTIFY_DETAIL.PointerRoot)
  return plan
}

const normalise = (state, id) => {
  if (id === FOCUS.None || id === FOCUS.PointerRoot) return id
  return focus_record(state, id) === null ? FOCUS.None : id
}

const focus_plan = (state, from, to) => {
  const source = normalise(state, from)
  const target = normalise(state, to)
  if (source === target) return []
  const root = state.resources.get(state.screen.root)
  if (root === undefined || root === null) return []
  const sourceWindow = focus_record(state, source)
  const targetWindow = focus_record(state, target)
  if (sourceWindow === null || targetWindow === null) return root_change(state, source, target, root)
  return window_change(state, sourceWindow, targetWindow)
}

const deliver_plan = (state, plan, mode, master = null) => {
  for (const { window, type, detail } of plan) {
    if (is_core_master(state, master)) {
      deliver_masked(state, window, EVENT_MASK.FocusChange, (client, seq) =>
        focus_event(type, seq, { detail, event: window.id, mode }, client.little))
    }
    deliver_xi_focus(state, window, type === EVENT.FocusIn, detail, mode, master)
  }
}

export const notify_focus = (state, from, to, mode = NOTIFY_MODE.Normal, master = null) =>
  deliver_plan(state, focus_plan(state, from, to), mode, master)

export const notify_focus_in = (state, id, mode = NOTIFY_MODE.Normal, master = null) => {
  const window = focus_record(state, id)
  if (window !== null) deliver_plan(state, [{ window, type: EVENT.FocusIn, detail: NOTIFY_DETAIL.Nonlinear }], mode, master)
}

export const apply_focus = (state, focus, revertTo, master = null) => {
  const keyboard = keyboard_of(state, master) ?? state.input.keyboard
  const previous = keyboard.focus
  keyboard.revertTo = revertTo
  input(state).set_focus(state, focus, revertTo, master)
  notify_focus(state, previous, focus, NOTIFY_MODE.Normal, master)
  return null
}

const viewable_ancestor = (state, window) => {
  for (let current = parent_of(state, window); current !== null; current = parent_of(state, current)) {
    if (is_viewable(state, current)) return current
  }
  return null
}

const revert_target = (state, window, revertTo) => {
  if (revertTo === REVERT.None) return FOCUS.None
  if (revertTo === REVERT.PointerRoot) return FOCUS.PointerRoot
  return viewable_ancestor(state, window)?.id ?? FOCUS.None
}

const release_focus_of = (state, window, force, master) => {
  const keyboard = keyboard_of(state, master) ?? state.input.keyboard
  const focus = keyboard.focus
  const focused = focus_record(state, focus)
  if (focused === null) return
  if (focused !== window && !is_ancestor(state, window, focused)) return
  if (!force && is_viewable(state, focused)) return
  const revertTo = keyboard.revertTo ?? REVERT.None
  const target = revert_target(state, focused, revertTo)
  const next = revertTo === REVERT.Parent ? REVERT.None : revertTo
  keyboard.revertTo = next
  input(state).set_focus(state, target, next, master)
  notify_focus(state, focus, target, NOTIFY_MODE.Normal, master)
}

export const release_focus = (state, window, { force = false } = {}, master = null) => {
  if (master !== null) return release_focus_of(state, window, force, resolve_master(state, master))
  const masters = masters_of(state)
  if (masters === null || masters.size === 0) return release_focus_of(state, window, force, null)
  for (const pair of masters.values()) release_focus_of(state, window, force, pair)
}

const set_input_focus = (ctx) => {
  const revertTo = ctx.req.data
  const focus = ctx.req.r.u32()
  ctx.req.r.u32()
  if (focus !== FOCUS.None && focus !== FOCUS.PointerRoot) {
    const window = ctx.res(focus, 'window')
    if (window === null) return ctx.error(ERROR.Window, focus)
    if (!is_viewable(ctx.state, window)) return ctx.error(ERROR.Match, focus)
  }
  if (!Object.values(REVERT).includes(revertTo)) return ctx.error(ERROR.Value, revertTo)
  return apply_focus(ctx.state, focus, revertTo)
}

const get_input_focus = (ctx) => {
  const keyboard = keyboard_of(ctx.state) ?? ctx.state.input.keyboard
  return ctx.reply(keyboard.revertTo, (w) => w.u32(keyboard.focus))
}

const query_keymap = (ctx) => {
  const bits = new Uint8Array(32)
  const keyboard = keyboard_of(ctx.state) ?? ctx.state.input.keyboard
  for (const code of keyboard.keysDown ?? ctx.state.input.keysDown ?? []) {
    if (code < 0 || code > 255) continue
    bits[code >> 3] |= 1 << (code & 7)
  }
  return ctx.reply(0, (w) => w.bytes(bits))
}

const bell = (ctx) => {
  ctx.state.lastBell = (ctx.req.data << 24) >> 24
  return null
}

export const INPUT_HANDLERS = {
  [CORE.QueryPointer]: query_pointer,
  [CORE.GetMotionEvents]: get_motion_events,
  [CORE.TranslateCoordinates]: translate_coordinates,
  [CORE.WarpPointer]: warp_pointer,
  [CORE.SetInputFocus]: set_input_focus,
  [CORE.GetInputFocus]: get_input_focus,
  [CORE.QueryKeymap]: query_keymap,
  [CORE.Bell]: bell,
}
