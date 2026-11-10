// sync — counters, alarms, awaits and fences behind the SYNC extension.
//
// Values are JavaScript numbers: exact for every counter a client and a
// 120 Hz vblank clock produce, and the wire split keeps the INT64 shape.

import { SYNC_ALARM_STATE, SYNC_TEST_TYPE, SYNC_VALUE_TYPE } from 'rt:x11/server/protocol/sync.js'
import { free_resource } from 'rt:x11/server/resources.js'
import { alarm_event, counter_event } from './sync-events.js'

const SERVERTIME_ID = 0x1ff00
const MSC_ID = 0x1ff01
const NO_VBLANK = Object.freeze({
  current_msc: () => 0,
  vblank_ust: (_state, msc) => msc * 1000,
})

const vblank_of = (state) => state.hooks.ext?.vblank ?? NO_VBLANK
const current_msc = (state, ust) => vblank_of(state).current_msc(state, ust)
const vblank_ust = (state, msc) => vblank_of(state).vblank_ust(state, msc)

const SYSTEM_SPECS = Object.freeze([
  { id: SERVERTIME_ID, name: 'SERVERTIME', resolution: 1 },
  { id: MSC_ID, name: 'MSC', resolution: 1 },
])

const COMPARISONS = Object.freeze([SYNC_TEST_TYPE.PositiveComparison, SYNC_TEST_TYPE.NegativeComparison])
const POSITIVE = Object.freeze([SYNC_TEST_TYPE.PositiveTransition, SYNC_TEST_TYPE.PositiveComparison])

const TEST_OF = Object.freeze({
  [SYNC_TEST_TYPE.PositiveTransition]: (old, value, target) => old < target && value >= target,
  [SYNC_TEST_TYPE.NegativeTransition]: (old, value, target) => old > target && value <= target,
  [SYNC_TEST_TYPE.PositiveComparison]: (old, value, target) => value >= target,
  [SYNC_TEST_TYPE.NegativeComparison]: (old, value, target) => value <= target,
})

const table_of = (state) => state.sync ?? (state.sync = { awaits: [], alarms: new Set() })

const test_holds = (testType, old, value, target) => (TEST_OF[testType] ?? TEST_OF[SYNC_TEST_TYPE.PositiveComparison])(old, value, target)

const is_comparison = (testType) => COMPARISONS.includes(testType)

const compare_holds = (state, condition) =>
  is_comparison(condition.testType) && test_holds(condition.testType, condition.counter.value, counter_value(state, condition.counter), condition.testValue)

const is_positive = (testType) => POSITIVE.includes(testType)

const event_base = (state) => state.byName?.get('SYNC')?.firstEvent ?? 0

const send_event = (client, bytes) => {
  if (client === undefined || client === null || client.closed === true) return null
  client.out.push(bytes)
  return null
}


const advance = (state, counter, value) => {
  const old = counter.value
  counter.value = value
  for (const trigger of [...counter.triggers]) fire_trigger(state, trigger, counter, old)
  return publish(state)
}

const advance_if = (state, counter, value) => (value === counter.value ? null : advance(state, counter, value))

const fire_trigger = (state, trigger, counter, old) => {
  if (trigger.alarm !== undefined) return alarm_check(state, trigger.alarm, counter, old)
  return await_check(state, trigger.waiter, trigger.condition, counter, old)
}

export const create_counter = (state, client, id, value) => {
  if (state.resources.has(id)) return 'id'
  const counter = { type: 'counter', id, owner: client.id, value, system: false, triggers: new Set() }
  counter.release = () => release_counter(state, counter)
  state.resources.set(id, counter)
  return null
}

export const destroy_counter = (state, counter) => {
  if (counter.system === true) return 'access'
  free_resource(state, counter.id)
  return null
}

export const set_counter_value = (state, counter, value) => {
  if (counter.system === true) return 'access'
  return advance(state, counter, value)
}

export const change_counter_value = (state, counter, amount) => {
  if (counter.system === true) return 'access'
  return advance(state, counter, counter.value + amount)
}

export const counter_value = (state, counter) =>
  counter.system === true ? system_value(state, counter, Date.now() * 1000) : counter.value

const deactivate_alarm = (state, alarm, counter) => {
  if (alarm.counter !== counter) return null
  alarm.counter = null
  alarm.state = SYNC_ALARM_STATE.Inactive
  return send_alarm_event(state, alarm, counter, alarm.testValue)
}

const release_counter = (state, counter) => {
  for (const alarm of table_of(state).alarms) deactivate_alarm(state, alarm, counter)
  for (const waiter of [...table_of(state).awaits]) {
    if (!waiter.conditions.some((condition) => condition.counter === counter)) continue
    deliver_await(state, waiter, counter)
  }
  return publish(state)
}

const attach_await = (waiter, condition) => {
  condition.trigger = { waiter, condition, alarm: undefined }
  condition.counter.triggers.add(condition.trigger)
  return null
}

const detach_await = (condition) => {
  if (condition.trigger === null) return null
  condition.counter.triggers.delete(condition.trigger)
  condition.trigger = null
  return null
}

const notify_holds = (condition, value) => {
  const diff = value - condition.testValue
  return is_positive(condition.testType) ? diff >= condition.threshold : diff <= condition.threshold
}

const deliver_await = (state, waiter, destroyed = null) => {
  if (waiter.done === true) return null
  waiter.done = true
  const table = table_of(state)
  table.awaits = table.awaits.filter((entry) => entry !== waiter)
  for (const condition of waiter.conditions) detach_await(condition)
  const events = []
  for (const condition of waiter.conditions) {
    const value = counter_value(state, condition.counter)
    if (condition.counter === destroyed) events.push({ condition, value, destroyed: true })
    else if (notify_holds(condition, value)) events.push({ condition, value, destroyed: false })
  }
  const base = event_base(state)
  events.forEach((event, index) => {
    const bytes = counter_event(base, waiter.client, event.condition, event.value, events.length - index - 1, event.destroyed)
    send_event(waiter.client, bytes)
  })
  return publish(state)
}

const await_check = (state, waiter, condition, counter, old) => {
  if (waiter.done === true) return null
  if (!test_holds(condition.testType, old, counter.value, condition.testValue)) return null
  return deliver_await(state, waiter, null)
}

export const add_await = (state, client, conditions) => {
  const waiter = { client, conditions: [], done: false }
  for (const request of conditions) {
    if (request.valueType !== SYNC_VALUE_TYPE.Absolute && request.valueType !== SYNC_VALUE_TYPE.Relative) return 'value'
    if (!(request.testType in TEST_OF)) return 'value'
    const current = counter_value(state, request.record)
    const testValue = request.valueType === SYNC_VALUE_TYPE.Absolute ? request.value : current + request.value
    waiter.conditions.push({ counter: request.record, id: request.record.id, testType: request.testType, testValue, threshold: request.threshold, trigger: null })
  }
  const ready = waiter.conditions.some((condition) => compare_holds(state, condition))
  if (ready === true) return deliver_await(state, waiter, null)
  for (const condition of waiter.conditions) attach_await(waiter, condition)
  table_of(state).awaits.push(waiter)
  return publish(state)
}

const subscribe = (alarm, client, want) => {
  if (client.id === alarm.owner) {
    alarm.events = want
    return null
  }
  if (want === true) alarm.subscribers.set(client.id, client)
  else alarm.subscribers.delete(client.id)
  return null
}

const apply_alarm = (state, alarm, client, values) => {
  const previous = alarm.counter
  if (values.counter !== undefined) {
    const counter = state.resources.get(values.counter) ?? null
    if (values.counter !== 0 && (counter === null || counter.type !== 'counter')) return 'counter'
    alarm.counter = values.counter === 0 ? null : counter
  }
  if (values.valueType !== undefined) {
    if (values.valueType !== SYNC_VALUE_TYPE.Absolute && values.valueType !== SYNC_VALUE_TYPE.Relative) return 'value'
    alarm.valueType = values.valueType
  }
  if (values.value !== undefined) alarm.value = values.value
  if (values.testType !== undefined) {
    if (!(values.testType in TEST_OF)) return 'value'
    alarm.testType = values.testType
  }
  if (values.delta !== undefined) alarm.delta = values.delta
  if (values.delta !== undefined || values.testType !== undefined) {
    if (is_positive(alarm.testType) && alarm.delta < 0) return 'match'
    if (!is_positive(alarm.testType) && alarm.delta > 0) return 'match'
  }
  if (alarm.valueType === SYNC_VALUE_TYPE.Relative && alarm.counter === null) return 'match'
  if (values.counter !== undefined || values.valueType !== undefined || values.value !== undefined) {
    alarm.testValue = alarm.valueType === SYNC_VALUE_TYPE.Absolute ? alarm.value : counter_value(state, alarm.counter) + alarm.value
  }
  if (values.events !== undefined) subscribe(alarm, client, values.events !== 0)
  if (previous !== alarm.counter) {
    if (previous !== null) previous.triggers.delete(alarm.trigger)
    if (alarm.counter !== null) alarm.counter.triggers.add(alarm.trigger)
  }
  return null
}

const rearm = (alarm, value) => {
  if (alarm.delta === 0) return alarm.testValue
  if (!is_comparison(alarm.testType)) return alarm.testValue + alarm.delta
  const step = Math.abs(alarm.delta)
  if (alarm.testType === SYNC_TEST_TYPE.PositiveComparison) {
    if (value < alarm.testValue) return alarm.testValue
    return alarm.testValue + (Math.floor((value - alarm.testValue) / step) + 1) * step
  }
  if (value > alarm.testValue) return alarm.testValue
  return alarm.testValue - (Math.floor((alarm.testValue - value) / step) + 1) * step
}

const fire_alarm = (state, alarm, counter) => {
  if (alarm.state !== SYNC_ALARM_STATE.Active) return null
  if (alarm.delta === 0 && is_comparison(alarm.testType)) alarm.state = SYNC_ALARM_STATE.Inactive
  const alarmValue = alarm.testValue
  const next = alarm.state === SYNC_ALARM_STATE.Active ? rearm(alarm, counter_value(state, counter)) : alarmValue
  send_alarm_event(state, alarm, counter, alarmValue)
  alarm.testValue = next
  return null
}

const alarm_check = (state, alarm, counter, old) => {
  if (alarm.state !== SYNC_ALARM_STATE.Active) return null
  if (!test_holds(alarm.testType, old, counter.value, alarm.testValue)) return null
  return fire_alarm(state, alarm, counter)
}

const event_clients = (alarm) => {
  const clients = []
  if (alarm.events === true) clients.push(alarm.client)
  for (const client of alarm.subscribers.values()) clients.push(client)
  return clients
}

const send_alarm_event = (state, alarm, counter, alarmValue) => {
  const base = event_base(state)
  const value = counter === null ? 0 : counter_value(state, counter)
  for (const client of event_clients(alarm)) send_event(client, alarm_event(base, client, alarm, value, alarmValue))
  return null
}

const arm_alarm = (state, alarm) => {
  alarm.state = SYNC_ALARM_STATE.Active
  if (alarm.counter === null) alarm.state = SYNC_ALARM_STATE.Inactive
  else if (test_holds(alarm.testType, counter_value(state, alarm.counter), counter_value(state, alarm.counter), alarm.testValue)) fire_alarm(state, alarm, alarm.counter)
  return publish(state)
}

export const create_alarm = (state, client, id, values) => {
  if (state.resources.has(id)) return 'id'
  const alarm = {
    type: 'alarm', id, owner: client.id, client,
    counter: null, valueType: SYNC_VALUE_TYPE.Absolute, value: 0,
    testType: SYNC_TEST_TYPE.PositiveComparison, delta: 1, events: true,
    state: SYNC_ALARM_STATE.Inactive, testValue: 0, subscribers: new Map(),
  }
  alarm.trigger = { alarm }
  const status = apply_alarm(state, alarm, client, values)
  if (status !== null) return status
  state.resources.set(id, alarm)
  alarm.release = () => release_alarm(state, alarm)
  table_of(state).alarms.add(alarm)
  return arm_alarm(state, alarm)
}

export const change_alarm = (state, alarm, client, values) => {
  const status = apply_alarm(state, alarm, client, values)
  if (status !== null) return status
  return arm_alarm(state, alarm)
}

export const destroy_alarm = (state, alarm) => {
  if (alarm.releasing === true) return null
  alarm.releasing = true
  alarm.state = SYNC_ALARM_STATE.Destroyed
  send_alarm_event(state, alarm, alarm.counter, alarm.testValue)
  free_resource(state, alarm.id)
  return null
}

const release_alarm = (state, alarm) => {
  if (alarm.counter !== null) alarm.counter.triggers.delete(alarm.trigger)
  alarm.counter = null
  alarm.subscribers.clear()
  table_of(state).alarms.delete(alarm)
  return publish(state)
}

export const alarm_snapshot = (alarm) => ({
  counter: alarm.counter === null ? 0 : alarm.counter.id,
  valueType: alarm.valueType,
  value: alarm.testValue,
  testType: alarm.testType,
  delta: alarm.delta,
  events: alarm.events === true ? 1 : 0,
  state: alarm.state,
})

const system_value = (state, counter, ust) =>
  counter.name === 'SERVERTIME'
    ? Math.max(counter.value, Math.floor(ust / 1000))
    : Math.max(counter.value, current_msc(state, ust))

const TIMED = (alarm) =>
  alarm.state === SYNC_ALARM_STATE.Active && alarm.counter !== null && alarm.counter.system === true && is_positive(alarm.testType)

const due_ms = (state, counter, target) => {
  if (target <= counter_value(state, counter)) return null
  if (counter.name === 'SERVERTIME') return target
  return Math.ceil(vblank_ust(state, target) / 1000)
}

const alarm_due = (state, alarm) => (TIMED(alarm) === true ? due_ms(state, alarm.counter, alarm.testValue) : null)

const await_due = (state, waiter) => {
  let earliest = null
  for (const condition of waiter.conditions) {
    if (condition.counter.system !== true || !is_positive(condition.testType)) continue
    const at = due_ms(state, condition.counter, condition.testValue)
    if (at !== null && (earliest === null || at < earliest)) earliest = at
  }
  return earliest
}

export const sync_deadline = (state) => {
  const table = table_of(state)
  let earliest = Infinity
  for (const alarm of table.alarms) earliest = Math.min(earliest, alarm_due(state, alarm) ?? Infinity)
  for (const waiter of table.awaits) earliest = Math.min(earliest, await_due(state, waiter) ?? Infinity)
  return earliest
}

const publish = (state) => {
  state.syncDeadline = sync_deadline(state)
  return null
}

const system_record = (spec) => ({
  type: 'counter', id: spec.id, owner: 0, name: spec.name, resolution: spec.resolution,
  value: 0, system: true, triggers: new Set(),
})

export const system_counters = (state) => {
  if (state.syncSystem !== undefined) return state.syncSystem
  const table = new Map()
  const ust = Date.now() * 1000
  for (const spec of SYSTEM_SPECS) {
    const record = system_record(spec)
    record.value = system_value(state, record, ust)
    table.set(spec.name, record)
    state.resources.set(record.id, record)
  }
  state.syncSystem = table
  return table
}

const tick_system = (state, counter, value) => advance_if(state, counter, Math.max(value, counter.value))

export const sync_tick = (state, msc) => {
  const table = system_counters(state)
  const ust = Date.now() * 1000
  tick_system(state, table.get('SERVERTIME'), Math.floor(ust / 1000))
  tick_system(state, table.get('MSC'), msc === undefined ? current_msc(state, ust) : msc)
  return publish(state)
}
