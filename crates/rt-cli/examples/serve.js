// A `serve()` demo over `rt:std`.
//
//   jsrex run examples/serve.js
//
// Binds an HTTP/1.1 server, prints the port the OS assigned, then closes it —
// deterministic and terminating. A real server keeps the loop alive just by
// staying bound; remove the close and the process keeps serving.
import { serve, Response } from "rt:std";

const server = serve({ host: "127.0.0.1", port: 0, backlog: 128 }, (req) =>
  new Response("hello from jsrex\n", { status: 200, headers: { "x-path": req.url } })
);

console.log("bound on 127.0.0.1:" + server.port);

server.close();
console.log("closed");
