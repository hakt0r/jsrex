// SYNC 3.1 — counters, alarms, fences and the Await waitset on the wire.

import { SYNC, SYNC_ERROR, SYNC_CHANGE_ALARM, read_i64, write_i64 } from 'rt:x11/server/protocol/sync.js'
import { ERROR } from 'rt:x11/server/protocol/opcodes.js'
import {
  create_counter,
  destroy_counter,
  set_counter_value,
  change_counter_value,
  counter_value,
  create_alarm,
  change_alarm,
  destroy_alarm,
  alarm_snapshot,
  add_await,
  system_counters,
  sync_tick,
} from './sync-model.js'
import {
  create_fence,
  destroy_fence,
  reset_fence,
  set_fence_triggered,
  add_await_fence,
  query_fence,
} from './sync-fence.js'

const WAIT_CONDITION_BYTES = 28

const SYNC_STATUS = Object.freeze({
  counter: SYNC_ERROR.Counter,
  alarm: SYNC_ERROR.Alarm,
  fence: SYNC_ERROR.Fence,
})

const CORE_STATUS = Object.freeze({
  id: ERROR.IDChoice,
  value: ERROR.Value,
  match: ERROR.Match,
  access: ERROR.Access,
  length: ERROR.Length,
})

export const extension = {
  name: 'SYNC',
  handle(ctx) {
    system_counters(ctx.state)
    ctx.state.syncTick = sync_tick
    const r = ctx.req.r
    switch (ctx.req.data) {
      case SYNC.Initialize: return query_version(ctx, r)
      case SYNC.ListSystemCounters: return list_counters(ctx)
      case SYNC.CreateCounter: return create_counter_request(ctx, r)
      case SYNC.SetCounter: return set_counter_request(ctx, r)
      case SYNC.ChangeCounter: return change_counter_request(ctx, r)
      case SYNC.QueryCounter: return query_counter(ctx, r)
      case SYNC.DestroyCounter: return destroy_counter_request(ctx, r)
      case SYNC.Await: return await_request(ctx, r)
      case SYNC.CreateAlarm: return create_alarm_request(ctx, r)
      case SYNC.ChangeAlarm: return change_alarm_request(ctx, r)
      case SYNC.QueryAlarm: return query_alarm_request(ctx, r)
      case SYNC.DestroyAlarm: return destroy_alarm_request(ctx, r)
      case SYNC.SetPriority: return set_priority(ctx, r)
      case SYNC.GetPriority: return get_priority(ctx, r)
      case SYNC.CreateFence: return create_fence_request(ctx, r)
      case SYNC.TriggerFence: return trigger_fence_request(ctx, r, true)
      case SYNC.ResetFence: return trigger_fence_request(ctx, r, false)
      case SYNC.DestroyFence: return destroy_fence_request(ctx, r)
      case SYNC.QueryFence: return query_fence_request(ctx, r)
      case SYNC.AwaitFence: return await_fence_request(ctx, r)
      default: return ctx.bad()
    }
  },
}

const failure = (ctx, status, value) => {
  if (status === null) return null
  if (SYNC_STATUS[status] !== undefined) return ctx.error(ctx.extension.firstError + SYNC_STATUS[status], value)
  return ctx.error(CORE_STATUS[status], value)
}

const bad_counter = (ctx, id) => ctx.error(ctx.extension.firstError + SYNC_ERROR.Counter, id)
const bad_alarm = (ctx, id) => ctx.error(ctx.extension.firstError + SYNC_ERROR.Alarm, id)
const bad_fence = (ctx, id) => ctx.error(ctx.extension.firstError + SYNC_ERROR.Fence, id)

const query_version = (ctx, r) => {
  if (r.remaining >= 2) {
    r.u8()
    r.u8()
  }
  const [major, minor] = ctx.extension.version
  return ctx.reply(0, (w) => { w.u8(major); w.u8(minor) })
}

const list_counters = (ctx) => {
  const counters = [...system_counters(ctx.state).values()]
  return ctx.reply(0, (w) => {
    w.u32(counters.length).pad(20)
    for (const counter of counters) {
      w.u32(counter.id).i32(0).u32(counter.resolution).u16(counter.name.length)
      w.string8(counter.name)
      w.align()
    }
  })
}

const create_counter_request = (ctx, r) => {
  const id = r.u32()
  const value = read_i64(r)
  return failure(ctx, create_counter(ctx.state, ctx.client, id, value), id)
}

const set_counter_request = (ctx, r) => {
  const id = r.u32()
  const value = read_i64(r)
  const counter = ctx.res(id, 'counter')
  if (counter === null) return bad_counter(ctx, id)
  return failure(ctx, set_counter_value(ctx.state, counter, value), id)
}

const change_counter_request = (ctx, r) => {
  const id = r.u32()
  const amount = read_i64(r)
  const counter = ctx.res(id, 'counter')
  if (counter === null) return bad_counter(ctx, id)
  return failure(ctx, change_counter_value(ctx.state, counter, amount), id)
}

const query_counter = (ctx, r) => {
  const id = r.u32()
  const counter = ctx.res(id, 'counter')
  if (counter === null) return bad_counter(ctx, id)
  return ctx.reply(0, (w) => write_i64(w, counter_value(ctx.state, counter)))
}

const destroy_counter_request = (ctx, r) => {
  const id = r.u32()
  const counter = ctx.res(id, 'counter')
  if (counter === null) return bad_counter(ctx, id)
  return failure(ctx, destroy_counter(ctx.state, counter), id)
}

const read_wait_conditions = (r) => {
  if (r.remaining % WAIT_CONDITION_BYTES !== 0) return null
  const conditions = []
  while (r.remaining >= WAIT_CONDITION_BYTES) {
    conditions.push({
      counter: r.u32(),
      valueType: r.u32(),
      value: read_i64(r),
      testType: r.u32(),
      threshold: read_i64(r),
    })
  }
  return conditions
}

const await_request = (ctx, r) => {
  if (r.remaining === 0) return ctx.error(ERROR.Value, 0)
  const conditions = read_wait_conditions(r)
  if (conditions === null) return ctx.error(ERROR.Length, 0)
  for (const condition of conditions) {
    const record = ctx.res(condition.counter, 'counter')
    if (record === null) return bad_counter(ctx, condition.counter)
    condition.record = record
  }
  return failure(ctx, add_await(ctx.state, ctx.client, conditions), 0)
}

const popcount = (value) => {
  let count = 0
  let bits = value >>> 0
  while (bits !== 0) {
    count += bits & 1
    bits >>>= 1
  }
  return count
}

const alarm_word_count = (mask) => popcount(mask) + popcount(mask & (SYNC_CHANGE_ALARM.Value | SYNC_CHANGE_ALARM.Delta))

const alarm_values_fit = (r, mask) => r.remaining % 4 === 0 && r.remaining / 4 === alarm_word_count(mask)

const ALARM_FIELDS = Object.freeze([
  { bit: SYNC_CHANGE_ALARM.Counter, name: 'counter', read: (r) => r.u32() },
  { bit: SYNC_CHANGE_ALARM.ValueType, name: 'valueType', read: (r) => r.u32() },
  { bit: SYNC_CHANGE_ALARM.Value, name: 'value', read: (r) => read_i64(r) },
  { bit: SYNC_CHANGE_ALARM.TestType, name: 'testType', read: (r) => r.u32() },
  { bit: SYNC_CHANGE_ALARM.Delta, name: 'delta', read: (r) => read_i64(r) },
  { bit: SYNC_CHANGE_ALARM.Events, name: 'events', read: (r) => r.u32() },
])

const KNOWN_ALARM_BITS = ALARM_FIELDS.reduce((sum, field) => sum | field.bit, 0)

const read_alarm_values = (r, mask) => {
  const values = {}
  for (const field of ALARM_FIELDS) if ((mask & field.bit) !== 0) values[field.name] = field.read(r)
  return values
}

const create_alarm_request = (ctx, r) => {
  const id = r.u32()
  const mask = r.u32()
  if ((mask & ~KNOWN_ALARM_BITS) !== 0 || !alarm_values_fit(r, mask)) return ctx.error(ERROR.Length, 0)
  if (ctx.state.resources.has(id)) return ctx.error(ERROR.IDChoice, id)
  const values = read_alarm_values(r, mask)
  return failure(ctx, create_alarm(ctx.state, ctx.client, id, values), id)
}

const change_alarm_request = (ctx, r) => {
  const id = r.u32()
  const mask = r.u32()
  const alarm = ctx.res(id, 'alarm')
  if (alarm === null) return bad_alarm(ctx, id)
  if ((mask & ~KNOWN_ALARM_BITS) !== 0 || !alarm_values_fit(r, mask)) return ctx.error(ERROR.Length, 0)
  return failure(ctx, change_alarm(ctx.state, alarm, ctx.client, read_alarm_values(r, mask)), id)
}

const query_alarm_request = (ctx, r) => {
  const id = r.u32()
  const alarm = ctx.res(id, 'alarm')
  if (alarm === null) return bad_alarm(ctx, id)
  const snapshot = alarm_snapshot(alarm)
  return ctx.reply(0, (w) => {
    w.u32(snapshot.counter).u32(snapshot.valueType)
    write_i64(w, snapshot.value)
    w.u32(snapshot.testType)
    write_i64(w, snapshot.delta)
    w.u8(snapshot.events).u8(snapshot.state).pad(2)
  })
}

const destroy_alarm_request = (ctx, r) => {
  const id = r.u32()
  const alarm = ctx.res(id, 'alarm')
  if (alarm === null) return bad_alarm(ctx, id)
  return failure(ctx, destroy_alarm(ctx.state, alarm), id)
}

const client_of = (ctx, id) =>
  id === 0 ? ctx.client : ctx.state.clients.find((client) => client.id === id) ?? null

const set_priority = (ctx, r) => {
  const id = r.u32()
  const priority = r.i32()
  const client = client_of(ctx, id)
  if (client === null) return ctx.error(ERROR.Match, id)
  client.priority = priority
  return null
}

const get_priority = (ctx, r) => {
  const id = r.u32()
  const client = client_of(ctx, id)
  if (client === null) return ctx.error(ERROR.Match, id)
  return ctx.reply(0, (w) => w.i32(client.priority ?? 0))
}

const create_fence_request = (ctx, r) => {
  const drawable = r.u32()
  const id = r.u32()
  const triggered = r.u8() !== 0
  r.pad(3)
  if (ctx.res(drawable, 'drawable') === null) return ctx.error(ERROR.Drawable, drawable)
  return failure(ctx, create_fence(ctx.state, ctx.client, id, drawable, triggered), id)
}

const trigger_fence_request = (ctx, r, triggered) => {
  const id = r.u32()
  const fence = ctx.res(id, 'fence')
  if (fence === null) return bad_fence(ctx, id)
  if (triggered !== true) return failure(ctx, reset_fence(fence), id)
  return set_fence_triggered(ctx.state, fence, true)
}

const destroy_fence_request = (ctx, r) => {
  const id = r.u32()
  const fence = ctx.res(id, 'fence')
  if (fence === null) return bad_fence(ctx, id)
  return destroy_fence(ctx.state, fence)
}

const query_fence_request = (ctx, r) => {
  const id = r.u32()
  const fence = ctx.res(id, 'fence')
  if (fence === null) return bad_fence(ctx, id)
  if (fence.pointer === null || fence.pointer === undefined) {
    return ctx.reply(0, (w) => w.u8(fence.triggered === true ? 1 : 0).pad(3))
  }
  defer(async () => {
    const triggered = await query_fence(fence)
    ctx.client.out.push(ctx.reply(0, (w) => w.u8(triggered === true ? 1 : 0).pad(3)))
    return null
  })
  return null
}

const defer = (task) => Promise.resolve().then(task).catch((error) => {
  console.error('dominux: sync reply failed:', error?.stack ?? error)
  return null
})

const await_fence_request = (ctx, r) => {
  if (r.remaining === 0 || r.remaining % 4 !== 0) return ctx.error(ERROR.Value, 0)
  const ids = []
  while (r.remaining > 0) ids.push(r.u32())
  const fences = ids.map((id) => ctx.res(id, 'fence'))
  if (fences.some((fence) => fence === null)) return bad_fence(ctx, ids[fences.indexOf(null)])
  return add_await_fence(ctx.state, ctx.client, fences)
}
