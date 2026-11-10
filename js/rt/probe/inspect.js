const op = (name, ...args) => globalThis.core.op(name, ...args)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

let ready = null

const available = () => {
  if (ready !== null) return ready
  try {
    const id = op('op_core_inspect_open')
    op('op_core_inspect_close', id)
    ready = true
  } catch (error) {
    ready = false
  }
  return ready
}

const open = () => {
  const id = op('op_core_inspect_open')
  return {
    dispatch: (text) => op('op_core_inspect_send', id, text),
    poll: async () => {
      for (;;) {
        const messages = await op('op_core_inspect_poll', id)
        if (messages === null) return null
        if (messages.length > 0) return messages
        await sleep(2)
      }
    },
    close: () => op('op_core_inspect_close', id),
  }
}

/**
 * A CDP session on the runtime that is already running. `available()` is the
 * capability check; `open()` returns the session the debug probe pumps.
 */
export const live_inspector = { available, open }
