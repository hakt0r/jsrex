# Web platform — boot globals

These globals are installed at boot. There is no `rt:web` import; the fragments
in `js/rt/web/` are inlined into the runtime bootstrap before your entry module
runs. Use them directly:

```js
const digest = await crypto.subtle.digest('SHA-256', bytes)
const url = new URL('/api', 'https://example.com')
const blob = new Blob(['hello'], { type: 'text/plain' })
```

## Globals

### Encoding

`atob`, `btoa`, `TextEncoder`, `TextDecoder`, `TextEncoderStream`,
`TextDecoderStream`.

### Abort and errors

`AbortController`, `AbortSignal` (`abort`, `timeout`, `any`), `DOMException`,
`reportError`, `self`.

### Time

`performance.now`, `mark`, `measure`, `getEntries*`, `clearMarks`,
`clearMeasures`, `timeOrigin`.

### `crypto`

`crypto.getRandomValues`, `crypto.randomUUID`, and `crypto.subtle`:

| Family | Algorithms |
| --- | --- |
| Digest | `SHA-1`, `SHA-256`, `SHA-384`, `SHA-512` |
| HMAC | `HMAC` |
| AES | `AES-GCM`, `AES-CBC`, `AES-CTR`, `AES-KW` |
| Derive | `HKDF`, `PBKDF2` |
| EC | `ECDSA`, `ECDH`, `Ed25519`, `X25519` |
| RSA | `RSA-OAEP`, `RSASSA-PKCS1-v1_5`, `RSA-PSS`, keygen |

Keys can be imported/exported as JWK, SPKI, PKCS#8 or raw.

### Binary data

`Blob`, `File`, `FileReader`, `FormData`, `URL`, `URLPattern`.

### Streams

`ReadableStream` (with BYOB readers and `tee()`), `WritableStream`,
`TransformStream`, `CompressionStream`, `DecompressionStream`.

```js
const gz = new Blob([bytes]).stream().pipeThrough(new CompressionStream('gzip'))
```

### Events and messaging

`EventTarget`, `Event`, `CustomEvent`, `MessageChannel`, `MessagePort`,
`BroadcastChannel`, `EventSource`.

### Storage and locks

`localStorage`, `sessionStorage`, `navigator.locks` (cross-runtime,
event-driven), `navigator.hardwareConcurrency`, `navigator.userAgent`.

### DOM

A headless DOM with real HTML5 tree construction — no layout and no CSSOM:

```js
const doc = new DOMParser().parseFromString('<p class="x">hi</p>', 'text/html')
doc.querySelector('.x').textContent   // 'hi'
```

`document.createElement`, `innerHTML`, `querySelector(All)`, `template`,
`XMLSerializer`, and the usual node/element classes.

### Images

`createImageBitmap` (decode to pixels; no canvas).

### Fetch and WebSocket

Installed from `rt:http`/`rt:net` at boot; see [`rt:global`](./global.md).

## Notes

- This is a subset, not a conformance suite. Layout, CSSOM, canvas/swapchain and
  `AudioWorklet` are non-goals.
- `crypto.subtle` is implemented natively; it does not shell out to OpenSSL.
- The DOM parses and serializes correct trees, so server-side code and tests can
  use it; it does not paint.
