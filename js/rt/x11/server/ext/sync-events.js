// SYNC — the 32-byte CounterNotify and AlarmNotify event bodies.

import { SYNC_EVENT, write_i64 } from 'rt:x11/server/protocol/sync.js'
import { writer } from 'rt:x11/server/protocol/writer.js'

export const counter_event = (base, client, condition, value, count, destroyed) => {
  const w = writer({ little: client.little, size: 32 })
  w.u8(base + SYNC_EVENT.CounterNotify).u8(SYNC_EVENT.CounterNotify).u16(client.sequence & 0xffff)
  w.u32(condition.id)
  write_i64(w, condition.testValue)
  write_i64(w, value)
  w.u32(Date.now()).u16(count).u8(destroyed === true ? 1 : 0).pad(1)
  return w.finish()
}

export const alarm_event = (base, client, alarm, counterValue, alarmValue) => {
  const w = writer({ little: client.little, size: 32 })
  w.u8(base + SYNC_EVENT.AlarmNotify).u8(SYNC_EVENT.AlarmNotify).u16(client.sequence & 0xffff)
  w.u32(alarm.id)
  write_i64(w, counterValue)
  write_i64(w, alarmValue)
  w.u32(Date.now()).u8(alarm.state).pad(3)
  return w.finish()
}
