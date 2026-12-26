// RANDR — SetCrtcConfig validation, backend handoff and change events.
// hooks.ext.randr.configure(state, change) receives
//   { crtc, crtcId, outputId, outputIds, mode, modeId, x, y, rotation, reflect, off, primary }
// and returns a boolean, { ok, status } or Error. outputIds is the request list;
// outputId is the resolved target (the output being disabled when off is true).

import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import { RANDR_ERROR, RANDR_ROTATION, RANDR_SET_CONFIG } from 'rt:x11/server/protocol/randr.js'
import { deliver_to_client } from 'rt:x11/server/events.js'
import {
  active_outputs_of,
  crtc_exists,
  modes_of,
  output_active,
  output_of,
  outputs_of,
  possible_crtcs_of,
  touch_config,
} from './randr-outputs.js'
import { emit_crtc_change, emit_output_change, emit_screen_change } from './randr-events.js'

const SUCCESS = RANDR_SET_CONFIG.Success
const FAILED = RANDR_SET_CONFIG.Failed
const NO_ROTATION = RANDR_ROTATION.Rotate0

const parse_change = (r) => {
  const crtc = r.u32()
  r.u32()
  r.u32()
  const x = r.i16()
  const y = r.i16()
  const modeId = r.u32()
  const rotation = r.u16()
  r.skip(2)
  const count = Math.floor(r.remaining / 4)
  const outputIds = []
  for (let index = 0; index < count; index++) outputIds.push(r.u32())
  return { crtc, x, y, modeId, rotation, outputIds }
}

const warn_rotation = (state, rotation) => {
  if (state.randrWarnedRotation === true) return
  state.randrWarnedRotation = true
  console.error(`randr: rotation/reflect 0x${rotation.toString(16)} is not supported`)
}

const BAD_MATCH = [ERROR.Match, 0]

const mode_for = (state, modeId) =>
  modeId === 0 ? null : modes_of(state).find((candidate) => candidate.id === modeId) ?? null

const requested_outputs = (state, outputIds) => {
  const outputs = []
  for (const id of outputIds) {
    const output = output_of(state, id)
    if (output === null) return { error: [RANDR_ERROR.BadRROutput, id] }
    outputs.push(output)
  }
  return { outputs }
}

const bound_elsewhere = (output, crtc) =>
  output_active(output) && (output.crtc ?? 0) > 0 && output.crtc !== crtc

const can_attach = (output, crtc) => {
  if ((output.crtc ?? 0) === crtc) return true
  const possible = possible_crtcs_of(output)
  return possible.length === 0 || possible.includes(crtc)
}

const target_on_crtc = (state, crtc) => {
  const outputs = outputs_of(state)
  return outputs.find((output) => output.crtc === crtc && output_active(output)) ??
    outputs.find((output) => output.crtc === crtc) ?? null
}

const occupant_of = (state, crtc, target) =>
  outputs_of(state).find((output) => output.id !== target.id && output.crtc === crtc && output_active(output)) ?? null

const plan_enable = (state, parsed, target) => {
  if (target === null) return BAD_MATCH
  if (target.connected === false) return BAD_MATCH
  if (bound_elsewhere(target, parsed.crtc)) return BAD_MATCH
  if (!can_attach(target, parsed.crtc)) return BAD_MATCH
  if (occupant_of(state, parsed.crtc, target) !== null) return BAD_MATCH
  return null
}

const plan_disable = (parsed, target) => {
  if (target === null) return null
  if (bound_elsewhere(target, parsed.crtc)) return BAD_MATCH
  return null
}

const change_of = (parsed, target, mode, off) => ({
  crtc: parsed.crtc,
  crtcId: (target?.drmCrtcId ?? 0) > 0
    ? target.drmCrtcId
    : (target?.crtc ?? 0) > 0 ? target.crtc : parsed.crtc,
  outputId: target?.id ?? 0,
  outputIds: [...parsed.outputIds],
  mode,
  modeId: parsed.modeId,
  x: parsed.x,
  y: parsed.y,
  rotation: NO_ROTATION,
  reflect: 0,
  off,
  primary: target?.primary === true,
})

const plan_change = (ctx) => {
  const parsed = parse_change(ctx.req.r)
  if (!crtc_exists(ctx.state, parsed.crtc)) return { error: [RANDR_ERROR.BadRRCrtc, parsed.crtc] }
  const mode = mode_for(ctx.state, parsed.modeId)
  if (parsed.modeId !== 0 && mode === null) return { error: [RANDR_ERROR.BadRRMode, parsed.modeId] }
  const resolved = requested_outputs(ctx.state, parsed.outputIds)
  if (resolved.error !== undefined) return { error: resolved.error }
  if (parsed.rotation !== 0 && parsed.rotation !== NO_ROTATION) {
    warn_rotation(ctx.state, parsed.rotation)
    return { error: [ERROR.Match, 0] }
  }
  if (parsed.outputIds.length > 1) return { error: BAD_MATCH }
  if (parsed.modeId !== 0) {
    const target = resolved.outputs[0] ?? target_on_crtc(ctx.state, parsed.crtc)
    const failure = plan_enable(ctx.state, parsed, target)
    if (failure !== null) return { error: failure }
    return { change: change_of(parsed, target, mode, false) }
  }
  const target = resolved.outputs[0] ?? target_on_crtc(ctx.state, parsed.crtc)
  const failure = plan_disable(parsed, target)
  if (failure !== null) return { error: failure }
  return { change: change_of(parsed, target, null, true) }
}

const change_reply = (ctx, status) => {
  deliver_to_client(ctx.client, ctx.reply(status, (w) => w.u32(ctx.state.time)))
  return null
}

const outcome_of = (outcome) => {
  if (outcome instanceof Error) return { ok: false, status: FAILED }
  if (typeof outcome === 'boolean') return { ok: outcome, status: outcome ? SUCCESS : FAILED }
  if (outcome === null || outcome === undefined) return { ok: false, status: FAILED }
  if (typeof outcome === 'object') {
    const status = typeof outcome.status === 'number' ? outcome.status : null
    if (typeof outcome.ok === 'boolean') {
      const ok = outcome.ok && (status === null || status === SUCCESS)
      return { ok, status: status ?? (ok ? SUCCESS : FAILED) }
    }
    if (status !== null) return { ok: status === SUCCESS, status }
  }
  return { ok: false, status: FAILED }
}

const mode_signature = (output) => {
  const raw = output?.mode
  if (typeof raw === 'string') return raw
  if (raw !== null && typeof raw === 'object') {
    return [
      raw.name ?? '', raw.hdisplay ?? raw.width ?? '', raw.vdisplay ?? raw.height ?? '',
      raw.vrefresh ?? '', raw.clock ?? '',
    ].join('x')
  }
  return output?.selectedMode ?? ''
}

const output_signature = (output) => [
  output.connected === false ? 0 : 1,
  output_active(output) ? 1 : 0,
  output.crtc ?? 0,
  output.x ?? 0,
  output.y ?? 0,
  output.width ?? 0,
  output.height ?? 0,
  output.mmWidth ?? 0,
  output.mmHeight ?? 0,
  output.primary === true ? 1 : 0,
  mode_signature(output),
].join(':')

const snapshot_of = (state) => {
  const outputs = new Map()
  for (const output of outputs_of(state)) {
    outputs.set(output.id, { signature: output_signature(output), crtc: output.crtc ?? 0 })
  }
  const layout = active_outputs_of(state)
    .map((output) => `${output.id}:${output.x ?? 0},${output.y ?? 0},${output.width ?? 0},${output.height ?? 0}`)
    .sort()
    .join('|')
  return {
    outputs,
    geometry: `${state.screen.width}x${state.screen.height}:${state.screen.mmWidth}x${state.screen.mmHeight}:${layout}`,
  }
}

const affected_outputs = (before, state, change) => {
  const ids = new Set()
  for (const id of change.outputIds) ids.add(id)
  if (change.outputId > 0) ids.add(change.outputId)
  for (const output of outputs_of(state)) {
    const previous = before.outputs.get(output.id)
    if (previous === undefined || previous.signature !== output_signature(output)) ids.add(output.id)
  }
  const outputs = outputs_of(state)
  const affected = []
  for (const id of ids) {
    const output = outputs.find((candidate) => candidate.id === id)
    if (output !== undefined) affected.push(output)
  }
  return affected
}

const affected_crtcs = (before, state, change, affected) => {
  const ids = new Set([change.crtc])
  for (const output of affected) {
    if (output_active(output) && (output.crtc ?? 0) > 0) ids.add(output.crtc)
    const previous = before.outputs.get(output.id)
    if (previous !== undefined && previous.crtc > 0) ids.add(previous.crtc)
  }
  return [...ids].filter((id) => id > 0)
}

const record_crtc = (state, change) => {
  state.randrCrtcs ??= new Map()
  state.randrCrtcs.set(change.crtc, {
    x: change.x,
    y: change.y,
    mode: change.modeId,
    outputs: [...change.outputIds],
    rotation: change.rotation,
    reflect: change.reflect,
    off: change.off,
  })
}

const change_done = (ctx, change, outcome, before) => {
  const result = outcome_of(outcome)
  if (!result.ok) return change_reply(ctx, result.status)
  touch_config(ctx.state)
  record_crtc(ctx.state, change)
  const after = snapshot_of(ctx.state)
  const affected = affected_outputs(before, ctx.state, change)
  const outputs = outputs_of(ctx.state)
  for (const crtc of affected_crtcs(before, ctx.state, change, affected)) {
    const output = outputs.find((candidate) => candidate.crtc === crtc && output_active(candidate)) ??
      outputs.find((candidate) => candidate.crtc === crtc) ?? null
    emit_crtc_change(ctx.state, output, crtc)
  }
  for (const output of affected) emit_output_change(ctx.state, output)
  if (before.geometry !== after.geometry) emit_screen_change(ctx.state)
  ctx.state.flushRequested = true
  return change_reply(ctx, SUCCESS)
}

const apply_change = (ctx, change) => {
  const hook = ctx.state.hooks.ext?.randr?.configure
  if (hook === undefined) return change_reply(ctx, FAILED)
  const before = snapshot_of(ctx.state)
  const outcome = hook(ctx.state, change)
  if (outcome !== null && typeof outcome?.then === 'function') {
    outcome.then(
      (result) => change_done(ctx, change, result, before),
      (error) => change_done(ctx, change, error, before),
    )
    return null
  }
  return change_done(ctx, change, outcome, before)
}

export const set_crtc_config = (ctx) => {
  const plan = plan_change(ctx)
  if (plan.error !== undefined) return ctx.error(plan.error[0], plan.error[1])
  return apply_change(ctx, plan.change)
}

export const set_output_primary = (ctx, r) => {
  r.u32()
  const id = r.u32()
  if (id !== 0 && output_of(ctx.state, id) === null) return ctx.error(RANDR_ERROR.BadRROutput, id)
  ctx.state.randrPrimary = id
  ctx.state.hooks.ext?.randr?.primary?.(ctx.state, id)
  touch_config(ctx.state)
  emit_screen_change(ctx.state)
  return null
}
