// Hello-world HTTP benchmark target.
//
//   jsrex run examples/bench_serve.js
//
// Binds a keep-alive HTTP/1.1 server on a fixed port and serves forever.
// One handler, one small response, no allocation in steady state.
import { serve, Response } from "rt:std";

const BODY = "hello world\n";
const PORT = 18080;

const server = serve(
  { host: "127.0.0.1", port: PORT, backlog: 1024 },
  () => new Response(BODY, { headers: { "content-type": "text/plain" } }),
);

console.log("listening:" + server.port);
