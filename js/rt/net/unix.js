// rt:net Unix stream sockets, listeners and datagrams.
//
//   const sock = await unix.connect({ path: '/run/user/1000/bus' })
//   const listener = await unix.listen({ path: '/tmp/x.sock' })
//   const peer = await listener.accept()
//   const dgram = await unix.dgram.bind({ path: '/tmp/x.dgram' })

import { OPS, native } from './bridge.js'
import { StreamListener, StreamSocket } from './stream.js'
import { unix_address } from './unix-address.js'
import { UnixDatagram } from './dgram.js'

/** A connected Unix stream socket. */
export class UnixSocket extends StreamSocket {
  /** Connect to a path string or `{ path }` / `{ abstract }` address. */
  async connect(address) {
    const reply = await native(OPS.unixConnect, unix_address(address))
    return this._attach(reply)
  }
}

/** A listening Unix stream socket (path or abstract). */
export class UnixListener extends StreamListener {
  constructor() {
    super()
    this._socket_class = UnixSocket
  }

  /** Listen on a path/abstract address, or adopt an inherited listener `{ fd }`. */
  async listen(address, options = {}) {
    const fields = unix_address(address, { fd: true })
    const args = { transport: 'unix', ...fields, backlog: options.backlog ?? 128 }
    if (options.mode !== undefined && options.mode !== null) args.mode = Number(options.mode)
    if (options.fd !== undefined && options.fd !== null) args.fd = Number(options.fd)
    return this._listen(args)
  }
}

/** Unix sockets: streams, listeners and datagrams. */
export const unix = {
  connect: (address) => new UnixSocket().connect(address),
  listen: (address, options = {}) => new UnixListener().listen(address, options),
  dgram: {
    bind: (address, options = {}) => new UnixDatagram().bind(address, options),
  },
  closeFd: (fd) => native(OPS.unixCloseFd, Number(fd)),
}
