# Decoupling every capability

The goal is that **no capability is compiled into the binary unless the app
imports it**, and that a module costs nothing measurable versus a linked op.
This page is the concrete split: what moves, what it needs from the host, and
the performance contract at each step.

## What "decoupled" is allowed to cost

Three budgets, in order of importance:

1. **Call overhead.** A module op may sit on a hot path, so the fast-call shape
   (`FAST_U32_U32`, `FAST_U32_F64_F64`, `FAST_U32`) stays a first-class ABI
   feature. `crates/rt-core/tests/module_speed.rs` fails the build if a module op
   drops off V8's fast path. Today: **3.6 ns/call** module vs 3.1–3.5 native.
2. **Data movement.** Bytes **in** are borrowed from the JS value's backing
   store for the duration of the call (no copy, same as `#[op2] #[buffer]`).
   Bytes **out** are copied once into a fresh `Uint8Array` — exactly what a
   native op returning `Vec<u8>` already costs. Zero-copy *results* require the
   arena service below; until then, nothing is worse than the native path.
3. **State ownership.** A module owns its state in a `thread_local!`. That is
   correct for one runtime per thread, which is the model, but it is not correct
   for two runtimes sharing a thread (tests, `serve({ threads })` on an async
   executor). Tier 1 fixes that with an instance id.

## Tiers

| Tier | Shape | Host services | Examples |
| --- | --- | --- | --- |
| 0 | sync, no host services | none | `rt:demo` ✅, `rt:desktop` ✅, `rt:ui` ✅, `rt:dev` ✅, `rt:secrets` ✅, `rt:systemd` ✅, `rt:ffi` ✅ |
| 1 | sync, per-runtime state | `instance()` | `rt:gpu` ✅, `rt:audio` ✅, `rt:tokenize` ✅, `rt:web` ✅, `rt:async` |
| 2 | blocking async | `complete()` | `rt:auth` ✅, `rt:fcgi` ✅, `rt:async`, `rt:cells` (SQLite) |
| 3 | reactor-bound | arena + submit + cancel + publish | `rt:net`, `rt:http`, `rt:quic`, `rt:io`, `rt:bus`, `rt:stun`, `rt:os`, `rt:proc` |
| 4 | needs construction config | `config()` | `rt:workers` (parent vs worker role) |

Tier 0 and the sync tier-1 modules are shipped: `rt:ui`, `rt:dev`,
`rt:secrets`, `rt:systemd`, `rt:ffi`, `rt:desktop`, `rt:gpu`, `rt:audio`,
`rt:web` and `rt:tokenize`. Each carries its state in a `thread_local!`, which
is correct for one runtime per thread and is today's model. `HostV1::instance()`
is in the ABI so a module can key state per runtime when two runtimes share a
thread; the shipped modules still use the plain `thread_local!`. `rt:gpu` is
the largest single size win (`wgpu` leaves the binary).

One honest caveat: `rt:gpu` had six `async` ops. The synchronous ABI runs them
to completion (`block_on`) and returns the value, so `js/rt/web/gpu.js` wraps
those four promise-returning calls in `Promise.resolve(...)`. The surface is
unchanged; the wait is now inside the call. The async service in tier 2 removes
that wait from the op path.

## The host surface (additive, same ABI table)

`HostV1` grows by appending fields; `abi` is bumped only for an incompatible
layout. A module is pinned to the exact build anyway, so there is no negotiation.

What `HostV1` carries today (ABI v2):

```rust
pub struct HostV1 {
    pub abi: u32,
    pub log: Option<unsafe extern "C" fn(level: u32, message: Bytes)>,
    pub complete: Option<unsafe extern "C" fn(task: u64, out: *const Out)>,
    pub instance: Option<unsafe extern "C" fn() -> u64>,
    pub set_bus_member: Option<unsafe extern "C" fn(member: u64)>,
}
```

Each service is a plain function pointer, so the hot path stays a direct call;
there is no dyn dispatch on the op path. Additions are appended as more
`Option` fields. Tier 3 still
needs the arena (`alloc`/`view`/`free`), `submit`, `cancel` and
`publish`/`publish_bytes` appended before the reactor-bound crates can move,
and tier 4 needs `config()`.

## Per-crate map

Op counts are `#[op2]` handlers; async counts are the ops that currently await
the reactor or the blocking pool.

| Crate | Ops | async | Needs | Notes |
| --- | --- | --- | --- | --- |
| `rt-gpu` | 37 | 6 | tier 0 | **done** (thread-local device; `block_on` for six formerly-async ops) |
| `rt-audio` | 26 | 0 | tier 0 | **done** (thread-local graph) |
| `rt-web` | 32 | 0 | tier 0 + 1 | **done** (thread-local compression; crypto crates left the binary) |
| `rt-tokenize` | 3 | 0 | tier 0 | **done** (thread-local cache) |
| `rt-dev` | 2 | 0 | tier 0 | **done** |
| `rt-ui` | 8 | 0 | tier 0 | **done** (thread-local channel) |
| `rt-ffi` | 10 | 0 | tier 0 | **done** (thread-local handle table) |
| `rt-desktop` | 4 | 0 | tier 0 | **done** (built from `rt-os` with the `desktop,plugin` features) |
| `rt-secrets`, `rt-systemd`, `rt-demo` | 6, 11, 6 | 0 | tier 0 | **done** |
| `rt-auth` | 4 | all | tier 2 | **done** (module worker thread + `HostV1::complete`) |
| `rt-fcgi` | 1 | 1 | tier 2 | **done** (module worker thread + `HostV1::complete`) |
| `rt-async` | 11 | 2 | tier 2 | next: deferred wait/acquire; scope/waitgroup/semaphore maps |
| `rt-web` (locks, storage) | 5 | 1 | tier 1 + 2 | still core: one host cell store |
| `rt-cells` | 40 | 17 | tier 2 + 3 | SQLite off-loop; watch through `publish` |
| `rt-io` | 15 | 3 | tier 3 | ring file/dir ops; watchers via `publish` |
| `rt-bus` | 9 | 0 | tier 3 | queue + `publish` + `KIND_SHARED_BUFFER` arena |
| `rt-net/client` | ~40 | 8 | tier 3 | arena bodies + submit |
| `rt-net/server` | ~40 | 4 | tier 3 | accept/serve on the shared reactor |
| `rt-http/client` | ~10 | 3 | tier 3 | TLS lives in `rt-http-common` (stays core) |
| `rt-http/server` | ~35 | 1 | tier 3 | the server is core's `NetServer` today |
| `rt-quic` | 7 | 1 | tier 3 | |
| `rt-stun`/`rt-turn` | 14 | 9 | tier 3 | |
| `rt-os`/`rt-proc` | 19 | 5 | tier 3 + 2 | signals via `publish`, children via `complete` |
| `rt-workers` | 13 | 2 | tier 3 + 4 | messages land in host cells; needs parent/worker role |

## Ordering

1. **Tier 1.** Done except `rt:async`. `instance()` is in `HostV1`; `rt:gpu`,
   `rt:tokenize`, `rt:web` and `rt:audio` moved. This removed `wgpu`,
   `tokenizers` and the compression crates from the binary — the largest
   shrinking step — without touching the reactor. Remaining: `rt:async`'s
   per-runtime maps.
2. **Tier 2.** Done except `rt:async` and SQLite. `complete()` is in `HostV1`;
   a module does the work on its own thread and resolves the op's promise when
   it returns. `rt:auth` and `rt:fcgi` moved. Remaining: `rt:async`'s deferred
   waits and `rt:cells`' SQLite work.
3. **Tier 3.** arena + submit + cancel + publish. These services are not in
   `HostV1` yet; this is where `rt-net`, `rt-http`, `rt-quic`, `rt-io`,
   `rt-bus`, `rt-stun`, `rt:os` and `rt:proc` move. The reactor and the arenas
   stay in core; the module drives them.
4. **Tier 4.** `rt:workers`: the ops move, the worker *body* host stays in core
   because a worker is another `Runtime`.

## What stays in core, by design

- the JS engine and `deno_core`,
- the ESM loader and the embedded `js/rt` + `vendor` sources,
- the reactor and the arenas (tier 3 modules borrow them),
- the plugin loader and the manifest,
- the worker body host.

Everything else becomes a `.so`. `jsrex compile` records the `rt:` specifiers
the app reaches — starting from the app's sources and walking the embedded
`js/rt` modules transitively, so `rt:std` also records `rt:ffi` — in
`__jsrex_modules__`, so the compiled binary is the sandbox: uninstalled (or
unlisted) capability ⇒ the op is absent ⇒ the ordinary unknown-op throw. The
`.so` files themselves are not bundled; a compiled app still finds them through
`$JSREX_MODULES` or `<exe-dir>/modules`.

## Guardrails

- `module_speed.rs` gates the fast path; a new module op must declare its fast
  shape when it has one.
- Byte arguments are borrowed, never copied (ABI `KIND_BYTES`); byte results are
  copied once, matching the native `Vec<u8>` return. `KIND_SHARED_BUFFER` is
  the zero-copy exception for a module-owned region.
- One `publish` batch per tick (CONTRACTS §4): a module never wakes JS per event.
- No JSON on a hot path; add a typed `Arg` kind instead of stringifying.

## Adding a module

The step-by-step lives in [modules.md](./modules.md#adding-a-module); the parts
that matter to this split:

1. Keep the crate engine-free (no `deno_core`, no V8) and give it
   `crate-type = ["rlib", "cdylib"]` plus the `JREX_BUILD_ID` build script.
2. Export `jsrex_plugin_v1` with an `OpDesc` array. Pick the shape that matches
   the tier: `OpDesc::slow`, `OpDesc::with_fast`, or `OpDesc::deferred` (the op
   finishes on a module thread and calls `HostV1::complete`).
3. Add one `scripts/modules.sh` line, `<crate> <specifier> [features]`. If the
   crate is linked by another module-bearing crate, gate its table behind a
   Cargo feature and enable that feature only on its own line; an ungated
   `#[no_mangle]` table in an rlib is pulled into the linking cdylib and two
   tables collide (`rt-os`'s `plugin` feature).
4. Exercise it through the loader (`rt-plugin`'s `loader` feature) so the file,
   hash and build-id checks are part of the test.
