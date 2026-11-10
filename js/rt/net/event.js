// rt:net ServerSentEvent — one event, serialized to the event-stream wire format.

/** One Server-Sent Event, serialized to the `text/event-stream` wire format. */
export class ServerSentEvent {
  constructor(data = '', init = {}) {
    this.data = String(data)
    this.event = init.event ?? null
    this.id = init.id ?? null
    this.retry = init.retry ?? null
  }

  toString() {
    let out = ''
    if (this.event != null) out += `event: ${this.event}\n`
    if (this.id != null) out += `id: ${this.id}\n`
    if (this.retry != null) out += `retry: ${this.retry}\n`
    for (const line of this.data.split('\n')) out += `data: ${line}\n`
    return `${out}\n`
  }

  static format(data, init) {
    return new ServerSentEvent(data, init).toString()
  }
}
