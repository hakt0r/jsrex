const noop = () => {}

const drain = async (socket, session) => {
  for await (const frame of socket.frames()) {
    if (frame.type === 'text') session.dispatch(frame.data)
  }
}

const forward = async (socket, session) => {
  for (;;) {
    const messages = await session.poll()
    if (messages === null) return
    for (const message of messages) await socket.send(message)
  }
}

/**
 * Pipe a server WebSocket to a CDP session. `session` is the live inspector
 * handle: `dispatch(text)` in, `poll()` out (`null` ends the stream), `close()`.
 *
 * The socket is the transport; there is no second port.
 */
export const bridge = (socket, session) => {
  const tasks = [drain(socket, session).catch(noop), forward(socket, session).catch(noop)]
  Promise.allSettled(tasks).then(() => {
    session.close()
    socket.close(1000).catch(noop)
  })
}

/** Adapt a remote CDP WebSocket to the session shape `bridge` expects. */
export const remote_session = (url, WebSocket) => {
  const socket = new WebSocket(url)
  return {
    dispatch: (text) => socket.send(text),
    poll: () => socket.recv().then((frame) => (frame.type === 'close' ? null : [frame.data])),
    close: () => socket.close(),
  }
}
