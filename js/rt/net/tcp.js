// rt:net raw TCP listeners and connected streams.

import { OPS, native } from './bridge.js'
import { map_error, StreamListener, StreamSocket, timeout_ms } from './stream.js'
import { reasonError } from '../async/abort.js'

const the_error = (e) => e
const noop = () => {}

const connect_config = (host, port, options) => {
  if (host !== null && typeof host === 'object') return host
  return { ...options, host, port }
}

/** A connected TCP stream socket. */
export class TcpSocket extends StreamSocket {
  /** Connect to `{ host, port, timeout, signal, noDelay }` or `(host, port, options)`. */
  async connect(host, port, options = {}) {
    const config = connect_config(host, port, options)
    const signal = config.signal ?? null
    if (signal?.aborted) throw reasonError(signal)
    const target_port = Number(config.port)
    if (!Number.isInteger(target_port) || target_port < 0 || target_port > 65535) {
      throw new Error('rt:net tcp connect needs a port')
    }
    const context = native(OPS.tcpConnectNew)
    const cancel_id = typeof context === 'number' ? context : context.id
    let aborted = false
    const on_abort = () => {
      aborted = true
      Promise.resolve().then(() => native(OPS.tcpConnectCancel, cancel_id)).catch(noop)
    }
    signal?.addEventListener('abort', on_abort, { once: true })
    const ms = timeout_ms(config)
    const args = { id: cancel_id, host: config.host ?? '127.0.0.1', port: target_port }
    if (ms !== undefined) args.timeoutMs = ms
    const reply = await native(OPS.tcpConnect, args).catch(the_error)
    signal?.removeEventListener('abort', on_abort)
    if (aborted) throw reasonError(signal)
    if (reply instanceof Error) throw map_error(reply, ms)
    const socket = this._attach(reply)
    if (config.noDelay === true) socket.setNoDelay(true)
    return socket
  }
}

/** A listening TCP stream socket. */
export class TcpListener extends StreamListener {
  constructor() {
    super()
    this._socket_class = TcpSocket
  }

  /** Listen on `{ host, port, backlog, reusePort }` or adopt `{ fd }`. */
  async listen(options = {}) {
    const config = typeof options === 'number' ? { port: options } : options
    const port = Number(config.port ?? 0)
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      throw new Error('rt:net tcp listen needs a port between 0 and 65535')
    }
    const args = {
      transport: 'tcp',
      host: config.host ?? '127.0.0.1',
      port,
      backlog: config.backlog ?? 1024,
      reusePort: config.reusePort === true,
    }
    if (config.fd !== undefined && config.fd !== null) args.fd = Number(config.fd)
    return this._listen(args)
  }
}

/** Raw TCP listeners and clients: `tcp.listen`, `tcp.connect`. */
export const tcp = {
  listen: (options = {}) => new TcpListener().listen(options),
  connect: (host, port, options) => new TcpSocket().connect(host, port, options),
}
