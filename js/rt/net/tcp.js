// rt:net raw TCP listeners and accepted streams.

import { StreamListener, StreamSocket } from './stream.js'

/** A connected TCP stream socket. */
export class TcpSocket extends StreamSocket {}

/** A listening TCP stream socket. */
export class TcpListener extends StreamListener {
  constructor() {
    super()
    this._socket_class = TcpSocket
  }

  /** Listen on `{ host, port, backlog, reusePort }` or adopt `{ fd }`. */
  async listen(options = {}) {
    const config = typeof options === 'number' ? { port: options } : options
    const args = {
      transport: 'tcp',
      host: config.host ?? '127.0.0.1',
      port: config.port ?? 0,
      backlog: config.backlog ?? 1024,
      reusePort: config.reusePort === true,
    }
    if (config.fd !== undefined && config.fd !== null) args.fd = Number(config.fd)
    return this._listen(args)
  }
}

/** Raw TCP listeners: `const listener = await tcp.listen({ port: 0 })`. */
export const tcp = {
  listen: (options = {}) => new TcpListener().listen(options),
}
