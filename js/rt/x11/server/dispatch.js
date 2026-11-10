// dispatch — core opcode routing plus extension routing.

import { CORE } from './protocol/opcodes.js'

const route = (state, client, request, ctx, core, make_ctx) => {
  if (request.opcode === CORE.NoOperation) return null
  const handler = core[request.opcode]
  if (handler !== undefined) return handler(ctx)
  if (request.opcode >= 128) {
    const entry = state.byMajor.get(request.opcode)
    if (entry === undefined) return ctx.bad()
    const ext_ctx = make_ctx(state, client, request, entry)
    return entry.extension.handle(ext_ctx)
  }
  return ctx.bad()
}

const note_close_down_mode = (client, request) => {
  if (request.opcode === CORE.SetCloseDownMode) client.closeDownMode = request.data & 0xff
  return null
}

export const create_dispatch = ({ core, make_ctx }) => (state, client, request) => {
  note_close_down_mode(client, request)
  const ctx = make_ctx(state, client, request)
  return route(state, client, request, ctx, core, make_ctx)
}
