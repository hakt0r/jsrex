// core/selection — selection ownership and the request/notify handshake.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { selection_clear_event, selection_notify_event, selection_request_event } from '../protocol/events.js'
import * as selections from '../selections.js'
import { deliver_to_client } from '../events.js'
import { client_of } from './helpers.js'

const sequence_of = (client) => client.sequence & 0xffff

const send_selection_notify = (state, requestor, { selection, target, property, time }) => {
  const client = client_of(state, state.resources.get(requestor))
  if (client === null) return
  deliver_to_client(client, selection_notify_event(sequence_of(client), {
    time, requestor, selection, target, property,
  }, client.little))
}

const set_selection_owner = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const owner = r.u32()
  const selection = r.u32()
  const time = r.u32()
  if (owner !== 0 && ctx.res(owner, 'window') === null) return ctx.error(ERROR.Window, owner)
  const previous = selections.get_owner(state, selection)
  if (previous !== null && previous.owner !== owner) {
    const client = client_of(state, state.resources.get(previous.owner))
    if (client !== null) {
      deliver_to_client(client, selection_clear_event(sequence_of(client), {
        time, owner: previous.owner, selection,
      }, client.little))
    }
  }
  selections.set_owner(state, selection, owner, time)
  return null
}

const get_selection_owner = (ctx) => {
  const selection = ctx.req.r.u32()
  const record = selections.get_owner(ctx.state, selection)
  return ctx.reply(0, (w) => w.u32(record?.owner ?? 0))
}

const convert_selection = (ctx) => {
  const { state } = ctx
  const r = ctx.req.r
  const requestor = r.u32()
  const selection = r.u32()
  const target = r.u32()
  const property = r.u32()
  const time = r.u32()
  if (ctx.res(requestor, 'window') === null) return ctx.error(ERROR.Window, requestor)
  const record = selections.get_owner(state, selection)
  const owner = record === null ? null : state.resources.get(record.owner)
  const ownerClient = owner === null ? null : client_of(state, owner)
  if (ownerClient === null) {
    send_selection_notify(state, requestor, { selection, target, property: 0, time })
    return null
  }
  deliver_to_client(ownerClient, selection_request_event(sequence_of(ownerClient), {
    time,
    owner: record.owner,
    requestor,
    selection,
    target,
    property,
  }, ownerClient.little))
  return null
}

export const SELECTION_HANDLERS = {
  [CORE.SetSelectionOwner]: set_selection_owner,
  [CORE.GetSelectionOwner]: get_selection_owner,
  [CORE.ConvertSelection]: convert_selection,
}
