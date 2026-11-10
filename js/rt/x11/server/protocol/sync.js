// SYNC 3.1 minor opcodes, counter/alarm events, errors and trigger constants.

const TWO32 = 4294967296

export const read_i64 = (r) => r.i32() * TWO32 + r.u32()

export const write_i64 = (w, value) => w.i32(Math.floor(value / TWO32)).u32(value % TWO32)

export const SYNC = Object.freeze({
  Initialize: 0,
  ListSystemCounters: 1,
  CreateCounter: 2,
  SetCounter: 3,
  ChangeCounter: 4,
  QueryCounter: 5,
  DestroyCounter: 6,
  Await: 7,
  CreateAlarm: 8,
  ChangeAlarm: 9,
  QueryAlarm: 10,
  DestroyAlarm: 11,
  SetPriority: 12,
  GetPriority: 13,
  CreateFence: 14,
  TriggerFence: 15,
  ResetFence: 16,
  DestroyFence: 17,
  QueryFence: 18,
  AwaitFence: 19,
})

export const SYNC_ERROR = Object.freeze({
  Counter: 0,
  Alarm: 1,
  Fence: 2,
})

export const SYNC_EVENT = Object.freeze({
  CounterNotify: 0,
  AlarmNotify: 1,
})

export const SYNC_EVENT_MASK = Object.freeze({
  CounterNotify: 1 << 0,
  AlarmNotify: 1 << 1,
})

export const SYNC_VALUE_TYPE = Object.freeze({
  Absolute: 0,
  Relative: 1,
})

export const SYNC_TEST_TYPE = Object.freeze({
  PositiveTransition: 0,
  NegativeTransition: 1,
  PositiveComparison: 2,
  NegativeComparison: 3,
})

export const SYNC_ALARM_STATE = Object.freeze({
  Active: 0,
  Inactive: 1,
  Destroyed: 2,
})

export const SYNC_CHANGE_ALARM = Object.freeze({
  Counter: 1 << 0,
  ValueType: 1 << 1,
  Value: 1 << 2,
  TestType: 1 << 3,
  Delta: 1 << 4,
  Events: 1 << 5,
})
