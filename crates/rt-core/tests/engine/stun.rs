use super::support::run_bounded;

/// STUN and TURN through `rt:stun`, in one runtime on the real reactor:
/// a binding server answers the client, then a TURN allocation relays a
/// channel message to a real `rt:net` UDP peer and back.
#[test]
fn stun_and_turn_round_trip() {
    let body = r#"
import { stun, turn } from "rt:stun";
import { udp } from "rt:net";

const text = (bytes) => new TextDecoder().decode(bytes);

const binding_server = await stun.serve({ host: "127.0.0.1", port: 0 });
const binding = await stun.bind({ server: "127.0.0.1:" + binding_server.port });
if (binding.mapped.host !== "127.0.0.1") throw new Error("mapped host = " + binding.mapped.host);
if (binding.responseOrigin == null) throw new Error("missing RESPONSE-ORIGIN");
if (binding.responseOrigin.port !== binding_server.port) throw new Error("response origin port");
binding_server.close();

const turn_server = await turn.serve({
  host: "127.0.0.1",
  port: 0,
  realm: "jsrex.example",
  users: [{ username: "alice", password: "s3cret" }],
  relayIp: "127.0.0.1",
});
const allocation = await turn.allocate({
  server: "127.0.0.1:" + turn_server.port,
  username: "alice",
  password: "s3cret",
});
if (allocation.relayed.host !== "127.0.0.1") throw new Error("relayed host");

const peer = await udp.bind({ host: "127.0.0.1", port: 0 });
const peer_address = { host: "127.0.0.1", port: peer.localPort };
const channel = await allocation.channel(peer_address);
if (channel.channel < 0x4000 || channel.channel > 0x7fff) throw new Error("channel number");

await channel.send("ping");
const [received, from] = await peer.recv();
if (text(received) !== "ping") throw new Error("peer got " + text(received));
if (from.port !== allocation.relayed.port) throw new Error("relay source port");

await peer.send("pong", allocation.relayed);
const packet = await channel.recv();
if (text(packet.data) !== "pong") throw new Error("allocation got " + text(packet.data));
if (packet.from.port !== peer.localPort) throw new Error("peer source port");

await allocation.close();
turn_server.close();
peer.close();
console.log("engine-stun: ok");
"#;
    run_bounded("stun", body);
}
