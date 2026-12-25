# Streaming request and response bodies

Both directions can stream. Request bodies are exposed as a `ReadableStream`
(also async-iterable) under native backpressure; response bodies accept a live
`ReadableStream`.

```js
import { serve, Response } from 'rt:net'

serve(8080, async (request) => {
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(new TextEncoder().encode('first\n'))
      controller.enqueue(new TextEncoder().encode('second\n'))
      controller.close()
    },
  })
  return new Response(body, { headers: { 'content-type': 'text/plain' } })
})
```

The handler returns immediately. Native sends the response head once, then pulls
the stream only while the transport reports credit. Nothing buffers the whole
body and nothing queues without bound.

## Supported shapes

| Body | Wire | Notes |
| --- | --- | --- |
| `string`, bytes, `ArrayBuffer`, view | `content-length` | Existing buffered path |
| `file()` handle | `content-length`, zero-copy | Unchanged |
| `ReadableStream` | HTTP/1.1 `transfer-encoding: chunked`; HTTP/2 DATA | Streaming slice |
| `null` | `content-length: 0` | Unchanged |
| `sse(...)` | `text/event-stream` | Separate cell-driven path, unchanged |

A streamed response may not carry `content-length` or `transfer-encoding`:
`toDescriptor()` removes either header. `HEAD`, `1xx`, `204` and `304` never
receive a body; a stream attached to such a response is cancelled.

A stream id is single-use. It is released when the stream ends, errors, the
reader is cancelled, or the server/connection closes. Writing to an unknown or
finished id returns `-1`, which cancels the JS reader.

## Pull-driven backpressure

The loop glue calls `flushHttp`/`flushServers` once per drained batch. After the
response batch is submitted, each active stream asks native for credit and pulls
only when it is greater than zero:

1. If a previously pulled chunk has not been fully accepted, it is retried first;
   a partial accept leaves only the unaccepted tail in JS (at most one chunk per
   stream).
2. Otherwise one `reader.read()` is started; its chunk is written on the next
   tick, so a slow producer naturally yields an empty tick.
3. Native accepts only what its transport can take now and reports the accepted
   prefix:
   * **HTTP/2** — bounded by the connection send window, the stream send window,
     and the peer's max frame size.
   * **HTTP/1.1 (rt:http)** — bounded by socket writability: while a send is in
     flight, or with 64 KiB already queued, credit is zero and the chunk waits.
   * **HTTP/1.1 (rt:net)** — credit is the connection's 256 KiB transmit window
     minus everything queued for it (the accumulating slot, queued segments and
     the unsent tail of in-flight sends). A slow socket therefore closes the
     window; a send completion reopens it. There is no per-tick byte cap and no
     fixed chunk size: a large chunk is accepted up to the free window, and its
     remainder stays in JS.
4. On the read's `done`, a terminal zero-length chunk (HTTP/1.1) or an empty
   `END_STREAM` DATA frame (HTTP/2) closes the stream.

The `AbortSignal` passed as `init.signal` cancels the reader and drops the
stream. `server.close()` and a closed connection also drop native stream state
on the next tick.

## Proxy and SSE

* **SSE** (`sse(source)`) is a different mechanism: a native signal cell is
  polled each tick and an event frame is formatted natively. It stays open and
  ignores the response stream machinery.
* **`proxy()`** now passes the upstream `fetch` body through as a stream, so a
  large upstream is relayed under the same per-tick backpressure instead of
  being materialised with `await upstream.bytes()`.
* **`Request.forward()`** copies the request body (it is consumed with
  `await request.bytes()`), so a streamed upload is materialised only when the
  caller explicitly forwards it.

## Request bodies

`request.body` is a `ReadableStream` of `Uint8Array` chunks, and it is async
iterable. This is the same API on the plaintext `rt:net` server and on
`rt:http` (TLS or `{ h2c: true }`), for HTTP/1.1 (content-length and chunked)
and HTTP/2 DATA:

```js
import { serve, Response } from 'rt:net'

serve({ tls }, async (request) => {
  let bytes = 0
  let chunks = 0
  for await (const chunk of request.body) {
    bytes += chunk.length
    chunks += 1
  }
  return new Response(`received ${bytes} bytes in ${chunks} chunks`)
})
```

Getting the stream does not read anything. Pulling it asks native for at most
one bounded slice (64 KiB) per request per tick. A handler may also use
`request.body.getReader()`, and may be `async`: its response is queued and
submitted in dispatch order when it settles (a slow handler never blocks the
tick).

### Buffered compatibility

`await request.bytes()` (and `text()`, `json()`, `arrayBuffer()`, `blob()`,
`formData()`) still returns the whole body. If the stream was already pulled,
those methods throw a clear `TypeError`. `request.bodyBytes` stays available for
bodies native delivered whole (a small content-length body, or a body-less
request); for a streamed body it throws a `TypeError` directing the caller to
`bytes()` or `body`.

A body that is already complete in the read that carried its head keeps the
existing zero-copy buffered path (`bodyBytes` / `body` as a `BufRef` view). A
body that spans reads, a large `content-length` body, and any `chunked` body
that is not complete yet are dispatched immediately and streamed.

### Native backpressure

* **HTTP/1.1** — the newline-delimited chunk framing (and content-length
  accounting) is decoded incrementally into the stream on both `rt:net` and
  `rt:http`. At most **256 KiB** of decoded body is buffered per request; while
  that buffer is full the connection stops reading from the transport (the
  recv op is cancelled and re-armed once a pull drains the buffer). Chunk
  extensions and trailers are parsed (and trailers discarded). A request
  carrying both `chunked` and `content-length` is rejected as malformed
  (request smuggling).
* **HTTP/2** — a request whose body has not ended and has accumulated at least
  16 KiB is dispatched early and DATA frames are delivered as they arrive.
  Smaller bodies stay buffered until the end (preserving zero-copy and
  trailers). Native does **not** send `WINDOW_UPDATE` for request-body bytes
  until JS pulls them, so the peer's initial 65,535-byte stream window bounds the
  buffer and the producer naturally stops. A pull acknowledges exactly the bytes
  it returned.
* **Lifecycle** — a stream id is single-use. A connection close/client abort
  marks the JS reader cancelled (the stream errors). Cancelling or abandoning
  the reader on HTTP/1.1 closes the connection (the remaining body cannot be
  skipped safely); on HTTP/2 it resets the stream. A handler that responds
  without consuming a still-open body cancels it, and native state is freed.

`HEAD` and body-less requests are unchanged.

Streamed request chunks are copied out of the receive arena: the slot is reused
by later reads, so a chunk must own its bytes. A body that stays on the buffered
path keeps the existing zero-copy arena view.

## Limits

* **No request trailers are exposed.** HTTP/1.1 chunked trailers are parsed and
  discarded; HTTP/2 request trailers arriving after the streamed head are not
  surfaced (a body that completes in one read keeps the existing buffered
  `trailers` field).
* **No duplex push.** The handler pulls; there is no way to push extra request
  bytes into the native reader.
* HTTP/2 request flow control stops at the peer's window until a pull
  acknowledges bytes. A client that never gets a pull sees the upload stall,
  not an unbounded native buffer.
* The plaintext `rt:net` server allows one streaming response at most 256 KiB
  of queued (accumulating plus in-flight) bytes per connection; credit is the
  free part of that window, reported from the transmit queue. `rt:http` (TLS or
  `{ h2c: true }`) enforces socket/flow-control credit.
* HTTP/2 streaming is the normal DATA path and respects flow control. A reset
  stream (`RST_STREAM`) ends the response stream with `-1`.
* The in-house HTTP/1.1 and HTTP/2 **clients** decode chunked/DATA responses
  incrementally, so `fetch` consumes a streamed response without buffering the
  whole body. A plaintext (`rt:net`) request body supplied as a stream is sent
  with `transfer-encoding: chunked` and never buffered, so `proxy()` forwards a
  large upload chunk by chunk. A TLS/h2c request body is still materialised with
  a known length.
* The rustls 16 MiB plaintext buffer limit is unchanged. The `rt:http` HTTP/1.1
  stream window is still 64 KiB per connection; `rt:net` uses its 256 KiB
  transmit-queue window.

## Native seams

JS reaches the runtime through `core.op` only:

| Surface | Ops |
| --- | --- |
| rt:http response | `op_http_stream_open`, `_credit`, `_write`, `_cancel` |
| rt:http request | `op_http_request_pull`, `_cancel` |
| rt:net response | `op_net_stream_open`, `_credit`, `_write`, `_cancel` |
| rt:net request | `op_net_request_pull`, `_cancel` |
| rt:net fetch upload | `op_net_fetch_upload_register`, `op_net_fetch_upload`, `_cancel` |
| rt:http fetch upload | `op_http_fetch_upload_register`, `op_http_fetch_upload`, `_cancel` |

`ResponseDescriptor.sse_cell` carries the stream id when `sse` is false (a
native API convenience; JS uses `stream` in the descriptor).
