// pointer-focus — pointer crossing plans, core/XI2 delivery and focus sync.

import { EVENT, EVENT_MASK, NOTIFY_DETAIL, NOTIFY_MODE } from '../protocol/opcodes.js'
import { enter_leave_event } from '../protocol/events.js'
import { deliver_masked } from '../events.js'
import { deliver_xi_crossings } from '../ext/xinput-events.js'
import { is_core_master, keyboard_of, pointer_of, resolve_master } from '../input/masters.js'

const input_of = (state) => state.hooks?.input ?? {}
const ext_input_of = (state) => state.hooks?.ext?.input ?? {}
const pointer_hook = (state) => input_of(state).pointer_window ?? ext_input_of(state).pointer_window ?? null
const cursor_hook = (state) => input_of(state).sync_pointer_cursor ?? null
const mask_of = (state, master = null) => {
  const hook = input_of(state).state_mask ?? ext_input_of(state).state_mask
  return typeof hook === 'function' ? hook(state, master) ?? 0 : 0
}

const live_pointer = (state, master = null) => pointer_of(state, master) ?? state.input.pointer

const pointer_point = (state, master = null) => {
  const pointer = live_pointer(state, master)
  if (pointer === undefined || pointer === null) return { x: 0, y: 0 }
  return state.view?.active === true ? state.view.toLogical(pointer.x, pointer.y) : { x: pointer.x, y: pointer.y }
}

const origin_current = (state, window) => {
  let x = 0
  let y = 0
  for (let current = window; current && current.parent !== 0; current = state.resources.get(current.parent)) {
    x += current.x + current.borderWidth
    y += current.y + current.borderWidth
  }
  return { x, y }
}

const origin_snapshot = (path, index) => {
  let x = 0
  let y = 0
  for (let i = 1; i <= index; i++) {
    x += path[i].x + path[i].borderWidth
    y += path[i].y + path[i].borderWidth
  }
  return { x, y }
}

const path_index = (path, window) => path.findIndex((entry) => entry === window || entry.id === window.id)

const child_on = (path, window) => {
  const index = path_index(path, window)
  return index >= 0 && index < path.length - 1 ? path[index + 1].id : 0
}

const focus_window_of = (state, toPath, master = null) => {
  const focus = (keyboard_of(state, master) ?? state.input.keyboard).focus
  if (focus === 1) return toPath[toPath.length - 1] ?? null
  if (focus === 0) return null
  return state.resources.get(focus) ?? null
}

const is_focus = (state, window, focusWindow) => {
  if (focusWindow === null) return false
  for (let current = window; current; current = current.parent === 0 ? null : state.resources.get(current.parent)) {
    if (current === focusWindow || current.id === focusWindow.id) return true
    if (current.parent === 0) break
  }
  return false
}

const event_origin = (state, window, fromPath, toPath) => {
  if (state.resources.get(window.id) === window) return origin_current(state, window)
  const index = path_index(fromPath, window)
  return origin_snapshot(fromPath, index >= 0 ? index : toPath.length - 1)
}

const crossing_event = (state, window, type, detail, fromPath, toPath, mode, focusWindow, point) => {
  const origin = event_origin(state, window, fromPath, toPath)
  const child = type === EVENT.LeaveNotify
    ? child_on(fromPath, window) || child_on(toPath, window)
    : child_on(toPath, window)
  return {
    window,
    type,
    detail,
    mode,
    focus: is_focus(state, window, focusWindow),
    child,
    rootX: point.x,
    rootY: point.y,
    eventX: point.x - origin.x,
    eventY: point.y - origin.y,
    sameScreen: true,
  }
}

export const crossing_plan = (state, fromPath, toPath, mode = NOTIFY_MODE.Normal, master = null) => {
  const from = fromPath[fromPath.length - 1] ?? null
  const to = toPath[toPath.length - 1] ?? null
  if (from === null || to === null || from.id === to.id) return []
  const point = pointer_point(state, master)
  const focusWindow = focus_window_of(state, toPath, master)
  const plan = []
  const push = (window, type, detail) =>
    plan.push(crossing_event(state, window, type, detail, fromPath, toPath, mode, focusWindow, point))
  let common = 0
  while (common < fromPath.length && common < toPath.length && fromPath[common].id === toPath[common].id) common += 1
  if (common === fromPath.length) {
    push(from, EVENT.LeaveNotify, NOTIFY_DETAIL.Inferior)
    for (let i = common; i < toPath.length - 1; i++) push(toPath[i], EVENT.EnterNotify, NOTIFY_DETAIL.Virtual)
    push(to, EVENT.EnterNotify, NOTIFY_DETAIL.Ancestor)
  } else if (common === toPath.length) {
    push(from, EVENT.LeaveNotify, NOTIFY_DETAIL.Ancestor)
    for (let i = fromPath.length - 2; i >= common; i--) push(fromPath[i], EVENT.LeaveNotify, NOTIFY_DETAIL.Virtual)
    push(to, EVENT.EnterNotify, NOTIFY_DETAIL.Inferior)
  } else {
    push(from, EVENT.LeaveNotify, NOTIFY_DETAIL.Nonlinear)
    for (let i = fromPath.length - 2; i >= common; i--) push(fromPath[i], EVENT.LeaveNotify, NOTIFY_DETAIL.NonlinearVirtual)
    for (let i = common; i < toPath.length - 1; i++) push(toPath[i], EVENT.EnterNotify, NOTIFY_DETAIL.NonlinearVirtual)
    push(to, EVENT.EnterNotify, NOTIFY_DETAIL.Nonlinear)
  }
  return plan
}

const root_path = (state) => {
  const root = state.resources.get(state.screen.root) ?? null
  return root === null ? [] : [root]
}

const path_to_root = (state, window) => {
  const path = []
  for (let current = window; current; current = current.parent === 0 ? null : state.resources.get(current.parent)) {
    path.push(current)
    if (current.parent === 0) break
  }
  return path.reverse()
}

const active_grab_window = (state, master = null) => {
  const resolved = resolve_master(state, master)
  const grab = resolved?.grabs?.pointer ?? state.input.grabs?.pointer ?? null
  if (grab === null || grab.client?.closed === true) return null
  const window = state.resources.get(grab.window) ?? null
  return window?.type === 'window' ? window : null
}

const current_window = (state, master = null) => {
  const grab = active_grab_window(state, master)
  if (grab !== null) return grab
  const hook = pointer_hook(state)
  return typeof hook === 'function' ? hook(state, master) ?? null : null
}

const deliver_crossings = (state, plan, time, master = null) => {
  if (plan.length === 0) return
  if (is_core_master(state, master)) {
    const stateMask = mask_of(state, master)
    for (const crossing of plan) {
      const enter = crossing.type === EVENT.EnterNotify
      deliver_masked(state, crossing.window, enter ? EVENT_MASK.EnterWindow : EVENT_MASK.LeaveWindow, (client, seq) =>
        enter_leave_event(crossing.type, seq, {
          detail: crossing.detail, time, root: state.screen.root, event: crossing.window.id,
          child: crossing.child, rootX: crossing.rootX, rootY: crossing.rootY,
          eventX: crossing.eventX, eventY: crossing.eventY, state: stateMask,
          mode: crossing.mode, sameScreen: true, focus: crossing.focus,
        }, client.little))
    }
  }
  deliver_xi_crossings(state, plan, { time, master })
}

const set_path = (state, path, master = null) => {
  const to = path[path.length - 1] ?? null
  const pointer = live_pointer(state, master)
  if (pointer !== undefined && pointer !== null) {
    pointer.path = path
    pointer.window = to?.id ?? null
  }
  if (is_core_master(state, master)) state.xiPointerWindow = to?.id ?? null
  return to
}

export const capture_pointer_focus = (state, master = null) => {
  const target = current_window(state, master)
  if (target === null) return
  set_path(state, path_to_root(state, target), master)
}

export const sync_pointer_focus = (state, options = {}) => {
  const master = options.master ?? null
  const pointer = live_pointer(state, master) ?? state.input.pointer
  if (pointer.syncing === true) return []
  const target = options.window ?? current_window(state, master)
  if (target === null) return []
  pointer.syncing = true
  try {
    const fromPath = options.fromPath ?? pointer.path ?? root_path(state)
    const toPath = path_to_root(state, target)
    const plan = crossing_plan(state, fromPath, toPath, options.mode ?? NOTIFY_MODE.Normal, master)
    deliver_crossings(state, plan, options.time ?? state.time, master)
    const to = set_path(state, toPath, master)
    const pathChanged = fromPath.length !== toPath.length || fromPath.some((entry, index) => entry.id !== toPath[index].id)
    if (pathChanged) cursor_hook(state)?.(state, to, master)
    return plan
  } finally {
    pointer.syncing = false
  }
}
