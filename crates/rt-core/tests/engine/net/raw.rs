use super::super::support::{run_auto_bounded, unique_dir};

#[test]
fn raw_unix_streams_listener_datagram_and_wait_any_round_trip() {
    let dir = unique_dir("raw-net");
    let sock = dir.join("stream.sock");
    let dgram = dir.join("dgram.sock");
    let name = format!("jsrex-engine-dgram-{}", std::process::id());
    let source = format!(
        r#"
import {{ unix, tcp }} from 'rt:net'
import {{ waitAny, FD, uid, gid }} from 'rt:os'
import {{ closeFd, dupFd }} from 'rt:io'

const listener = await unix.listen({{ path: {sock} }})
const client = await unix.connect({{ path: {sock} }})
const server = await listener.accept({{ timeout: 2000 }})
ok(server !== null, 'accepted a stream')
eq(await server.peerAddress(), null, 'unix stream has no IP peer address')
const cred = await server.peerCred()
eq(cred.uid, uid(), 'peer uid')
eq(cred.gid, gid(), 'peer gid')
ok(cred.pid > 0, 'peer pid')

await client.sendmsg('hello')
const message = await server.recvmsg({{ timeout: 2000 }})
eq(decode(message.data), 'hello', 'stream payload')
message.data.release()
eq(await server.recvmsg({{ timeout: 0 }}), null, 'nonblocking recv is empty')

const waiting = waitAny([{{ fd: client.fd, events: FD.READABLE }}], {{ timeout: 1000 }})
await server.sendmsg('wake')
const ready = await waiting
eq(ready.length, 1, 'waitAny woke one fd')
eq(ready[0].fd, client.fd, 'waitAny fd')
ok((ready[0].events & FD.READABLE) !== 0, 'waitAny readable')
const woken = await client.recvmsg({{ timeout: 1000 }})
eq(decode(woken.data), 'wake', 'woken payload')
woken.data.release()
const duplicate = dupFd(client.fd)
ok(duplicate >= 0 && duplicate !== client.fd, 'dupFd returns a new descriptor')
closeFd(duplicate)
await client.close()
await server.close()
await listener.close()

const tl = await tcp.listen({{ host: '127.0.0.1', port: 0 }})
ok(tl.port > 0 && tl.fd >= 0, 'tcp listener bound')
await tl.close()

const receiver = await unix.dgram.bind({{ path: {dgram} }}, {{ passCred: true }})
const sender = await unix.dgram.bind({{ abstract: {name} }})
await sender.send('ping', {{ path: {dgram} }})
const dg = await receiver.recv({{ timeout: 2000 }})
eq(decode(dg.data), 'ping', 'datagram payload')
eq(dg.from.abstract, {name}, 'datagram source')
eq(dg.cred.uid, uid(), 'datagram cred uid')
dg.data.release()
eq(await receiver.recv({{ timeout: 0 }}), null, 'nonblocking datagram is empty')
await receiver.close()
await sender.close()
console.log('raw-net: ok')
"#,
        sock = format!("{:?}", sock.to_string_lossy()),
        dgram = format!("{:?}", dgram.to_string_lossy()),
        name = format!("{:?}", name),
    );
    run_auto_bounded("raw-net", &source);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn raw_tcp_client_connect_round_trips_times_out_and_sees_eof() {
    let source = r#"
import { tcp } from 'rt:net'

const listener = await tcp.listen({ host: '127.0.0.1', port: 0 })
const client = await tcp.connect({ host: '127.0.0.1', port: listener.port, timeout: 2000 })
ok(client.fd >= 0 && Number.isInteger(client.id), 'tcp client connected')
const server = await listener.accept({ timeout: 2000 })
ok(server !== null, 'accepted a tcp stream')
const peer = await server.peerAddress()
eq(peer.host, '127.0.0.1', 'tcp peer host')
ok(peer.port > 0, 'tcp peer port')

client.setNoDelay(true)
await client.sendmsg('ping')
const got = await server.recvmsg({ timeout: 2000 })
eq(decode(got.data), 'ping', 'client to server payload')
got.data.release()
await server.sendmsg('pong')
const back = await client.recvmsg({ timeout: 2000 })
eq(decode(back.data), 'pong', 'server to client payload')
back.data.release()

const timed = await rejection(client.recvmsg({ timeout: 20 }))
ok(timed !== null && (timed.name === 'TimeoutError' || timed.code === 'ETIMEDOUT'), 'recv timeout')

const controller = new AbortController()
const aborted = rejection(client.recvmsg({ signal: controller.signal }))
controller.abort()
const abort_error = await aborted
eq(abort_error.name, 'AbortError', 'recv abort')

const pre = new AbortController()
pre.abort()
const pre_error = await rejection(tcp.connect({ host: '127.0.0.1', port: listener.port, signal: pre.signal }))
eq(pre_error.name, 'AbortError', 'connect abort')

await server.close()
eq(await client.recvmsg({ timeout: 2000 }), null, 'EOF after server close')
await client.close()
await listener.close()

const refused = await rejection(tcp.connect({ host: '127.0.0.1', port: listener.port, timeout: 500 }))
ok(refused instanceof Error, 'connect to closed listener fails')
console.log('raw-tcp-connect: ok')
"#;
    run_auto_bounded("raw-tcp-connect", source);
}
