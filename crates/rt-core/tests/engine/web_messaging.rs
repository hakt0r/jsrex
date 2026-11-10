use super::support::run_bounded;

/// Channel messaging and broadcast channels installed at boot. Each test boots
/// the real engine and runs one module to completion; delivery rides the
/// runtime's timer, so the module awaits a short task before each assertion.
#[test]
fn message_channel_delivers_clones() {
    run_bounded("web-message-channel", CHANNEL_JS);
}

#[test]
fn broadcast_channel_fans_out() {
    run_bounded("web-broadcast-channel", BROADCAST_JS);
}

#[test]
fn message_port_transfers() {
    run_bounded("web-message-transfer", TRANSFER_JS);
}

#[test]
fn platform_objects_are_not_cloneable() {
    run_bounded("web-non-cloneable", NON_CLONEABLE_JS);
}

const CHANNEL_JS: &str = r#"
const received = []
const channel = new MessageChannel()
channel.port2.onmessage = (event) => received.push(event.data)
channel.port1.postMessage({ hello: "world", list: [1, 2] })
eq(received.length, 0, "delivery is asynchronous")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(received.length, 1, "message delivered on a task")
eq(received[0].hello, "world", "data is the structured clone")
eq(received[0].list.join(","), "1,2", "nested data clones")

channel.port1.postMessage({ list: [1, 2, 3] })
await new Promise((resolve) => setTimeout(resolve, 25))
received[1].list.push(9)
eq(received[1].list.length, 4, "the receiver owns its clone")
eq(received.length, 2, "two messages delivered")

const queued = []
const late = new MessageChannel()
late.port1.postMessage("a")
late.port1.postMessage("b")
late.port2.addEventListener("message", (event) => queued.push(event.data))
await new Promise((resolve) => setTimeout(resolve, 25))
eq(queued.length, 0, "addEventListener does not start the port")
late.port2.start()
await new Promise((resolve) => setTimeout(resolve, 25))
eq(queued.join(","), "a,b", "start() flushes the queue in order")

ok(throwsSync(() => channel.port1.postMessage(() => {})), "posting a function raises DataCloneError")

const buffer = new ArrayBuffer(8)
new Uint8Array(buffer)[0] = 5
const transferred = []
const move = new MessageChannel()
move.port2.onmessage = (event) => transferred.push(event.data)
move.port1.postMessage(buffer, [buffer])
eq(buffer.byteLength, 0, "the transferred ArrayBuffer is detached on the sender")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(transferred.length, 1, "the transferred message is delivered")
eq(transferred[0].byteLength, 8, "the received buffer has its bytes")
eq(new Uint8Array(transferred[0])[0], 5, "the bytes survived the transfer")

const owned = new ArrayBuffer(4)
new Uint8Array(owned)[0] = 7
const cloned = structuredClone(new Uint8Array(owned), { transfer: [owned] })
eq(owned.byteLength, 0, "structuredClone detaches the transferred buffer")
eq(cloned[0], 7, "structuredClone moves the bytes")
ok(throwsSync(() => structuredClone({}, { transfer: [new Uint8Array(4)] })), "a view is not transferable")
const dup = new ArrayBuffer(4)
ok(throwsSync(() => structuredClone({}, { transfer: [dup, dup] })), "a duplicate transfer raises DataCloneError")
const kept = new ArrayBuffer(8)
ok(throwsSync(() => structuredClone({ bad: () => {} }, { transfer: [kept] })), "a failed clone raises DataCloneError")
eq(kept.byteLength, 8, "a failed clone never detaches the transferred buffer")
"#;

const BROADCAST_JS: &str = r#"
const name = "engine-broadcast"
const a = new BroadcastChannel(name)
const b = new BroadcastChannel(name)
const seen = []
a.onmessage = (event) => seen.push("a:" + event.data)
b.onmessage = (event) => seen.push("b:" + event.data)
a.postMessage("hello")
eq(seen.length, 0, "broadcast is asynchronous")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(seen.join(","), "b:hello", "broadcast reaches every other channel, never the sender")
eq(a.name, name, "BroadcastChannel.name")

b.close()
a.postMessage("gone")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(seen.join(","), "b:hello", "a closed channel receives nothing")

const closed = new BroadcastChannel("engine-closed")
closed.close()
ok(throwsSync(() => closed.postMessage("x")), "posting to a closed BroadcastChannel raises InvalidStateError")

a.close()
"#;

const NON_CLONEABLE_JS: &str = r#"
import { UdpSocket, ServerWebSocket } from 'rt:net'

const cloneError = (value) => {
  try {
    structuredClone(value)
    return ''
  } catch (error) {
    return error.name
  }
}

eq(cloneError(new Request('http://x')), 'DataCloneError', 'Request is not cloneable')
eq(cloneError(new Response('x')), 'DataCloneError', 'Response is not cloneable')
eq(cloneError(new Headers({ a: 'b' })), 'DataCloneError', 'Headers is not cloneable')
eq(cloneError(new EventSource('http://x')), 'DataCloneError', 'EventSource is not cloneable')
eq(cloneError(Object.create(WebSocket.prototype)), 'DataCloneError', 'WebSocket is not cloneable')
eq(cloneError(Object.create(ServerWebSocket.prototype)), 'DataCloneError', 'ServerWebSocket is not cloneable')
eq(cloneError(Object.create(UdpSocket.prototype)), 'DataCloneError', 'UdpSocket is not cloneable')
ok(throwsSync(() => new MessageChannel().port1.postMessage(new Request('http://x'))), 'postMessage raises DataCloneError')
ok(throwsSync(() => structuredClone(new MessageChannel().port1)), 'a port outside the transfer list still raises DataCloneError')
"#;

const TRANSFER_JS: &str = r#"
const { port1, port2 } = new MessageChannel()
const received = []
port2.onmessage = (event) => received.push(event.data)
port2.postMessage("queued")
const [moved] = structuredClone([port1], { transfer: [port1] })
moved.onmessage = (event) => received.push("got:" + event.data)
moved.postMessage("x")
port1.postMessage("ignored")
await new Promise((resolve) => setTimeout(resolve, 25))
ok(received.includes("x"), "the moved port talks to the original peer")
ok(received.includes("got:queued"), "unread messages follow the moved port")
ok(!received.includes("ignored"), "the source port is closed")

const outer = new MessageChannel()
const inner = new MessageChannel()
const nested = []
inner.port2.onmessage = (event) => nested.push(event.data)
outer.port2.onmessage = (event) => event.data.nested.postMessage("through")
outer.port1.postMessage({ nested: inner.port1 }, [inner.port1])
inner.port1.postMessage("lost")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(nested.join(","), "through", "postMessage moves a nested port and closes the source")

const plain = new MessageChannel()
ok(throwsSync(() => structuredClone({ port: plain.port1 })), "a port outside the transfer list raises DataCloneError")
ok(throwsSync(() => structuredClone(plain.port1, { transfer: [] })), "a port needs an explicit transfer")
plain.port1.close()
ok(throwsSync(() => structuredClone({}, { transfer: [plain.port1] })), "a closed port is not transferable")

const dup = new MessageChannel()
const duplicated = [dup.port1, dup.port1]
ok(throwsSync(() => structuredClone({ port: dup.port1 }, { transfer: duplicated })), "a duplicate port raises DataCloneError")

const atomic = new MessageChannel()
const alive = []
atomic.port2.onmessage = (event) => alive.push(event.data)
ok(throwsSync(() => structuredClone({ port: atomic.port1, bad: () => {} }, { transfer: [atomic.port1] })), "a failed clone raises DataCloneError")
atomic.port1.postMessage("alive")
await new Promise((resolve) => setTimeout(resolve, 25))
eq(alive.join(","), "alive", "a failed clone never moves the port")

const buffer = new ArrayBuffer(4)
new Uint8Array(buffer)[0] = 9
const holder = structuredClone({ buffer }, { transfer: [buffer] })
eq(buffer.byteLength, 0, "the transferred ArrayBuffer is detached on the sender")
eq(holder.buffer.byteLength, 4, "the clone carries the moved bytes")
eq(new Uint8Array(holder.buffer)[0], 9, "the bytes survived the transfer")
"#;
