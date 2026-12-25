// ctx — the small view a request handler gets. No handler touches the socket.

import { close_fd } from './fds.js'
import { bad_request, x_error } from './protocol/errors.js'
import { reply } from './protocol/replies.js'
import { get_typed } from './resources.js'

export const make_ctx = (state, client, req, extension = null) => {
  const little = client.little
  const req_major = extension === null ? req.opcode : extension.major
  return {
    state,
    client,
    req,
    extension,
    little,
    reply(data, body) {
      return reply(req.seq, data, body, { little })
    },
    reply_fd(data, fd, body) {
      if (client.closed === true) {
        close_fd(state, fd)
        return null
      }
      client.out.push(reply(req.seq, data, body, { little }))
      client.outFds.push(fd)
      return null
    },
    empty(data = 0) {
      return reply(req.seq, data, undefined, { little })
    },
    error(code, value = 0) {
      return x_error(code, req.seq, value, req_major, extension === null ? 0 : req.data, little)
    },
    bad() {
      return bad_request(req.seq, req_major, extension === null ? 0 : req.data, little)
    },
    res(id, type = 'drawable') {
      return get_typed(state, id, type)
    },
    atom(name, onlyIfExists = false) {
      return state.atoms.intern(name, onlyIfExists)
    },
    atom_name(id) {
      return state.atoms.name(id)
    },
  }
}
