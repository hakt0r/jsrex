# Native modules — `rt:` capabilities as artifacts

Status: **implemented** for the ABI (v2), the manifest and the loader
(`crates/rt-plugin`). Fourteen capabilities ship as modules: `rt:demo` (the
reference fixture), `rt:systemd`, `rt:secrets`, `rt:ffi`, `rt:desktop`, `rt:ui`,
`rt:gfx`, `rt:dev`, `rt:gpu`, `rt:audio`, `rt:web`, `rt:tokenize`, `rt:auth` and
`rt:fcgi`. The per-crate plan for the rest is
[module-split.md](./module-split.md). `rt-http` is already split into
`rt-http-common` / `rt-http-client` / `rt-http-server` (and `rt-net` the same
way); their ops still live in core until the tier-3 host services land, but the
crate boundary and the separate-`.so` target exist. Module packaging is
`scripts/modules.sh`, which `tasks/release-artifacts.sh` calls.

## What ships as a module

| Specifier | Crate | Ops | State | Status |
| --- | --- | --- | --- | --- |
| `rt:demo` | `rt-plugin-demo` | 6 | none | shipped |
| `rt:systemd` | `rt-systemd` | 11 | none | shipped |
| `rt:secrets` | `rt-secrets` | 6 | thread-local store | shipped |
| `rt:ffi` | `rt-ffi` | 10 | thread-local handle table | shipped |
| `rt:desktop` | `rt-os` | 4 | none | shipped |
| `rt:ui` | `rt-ui` | 2 | none (SSR is pure Rust) | shipped |
| `rt:ui/webview` | `rt-ui-webview` | 7 | GTK thread + channel | shipped (desktop) |
| `rt:gpui` | `rt-gpui` | 7 | per-process UI thread | shipped (desktop) |
| `rt:gfx` | `rt-gfx` | 10 | per-window thread + GPU | shipped (desktop) |
| `rt:dev` | `rt-dev` | 2 | none | shipped |
| `rt:gpu` | `rt-gpu` | 37 | thread-local device | shipped |
| `rt:audio` | `rt-audio` | 26 | thread-local graph | shipped |
| `rt:web` | `rt-web` | 32 | thread-local compression | shipped |
| `rt:tokenize` | `rt-tokenize` | 3 | thread-local cache | shipped |
| `rt:auth` | `rt-auth` | 4 | module worker thread | shipped (deferred) |
| `rt:fcgi` | `rt-fcgi` | 1 | module worker thread | shipped (deferred) |
| `rt:http/client` | `rt-http-client` | client half | reactor + arenas | not shipped; needs tier-3 host services |
| `rt:http/server` | `rt-http-server` | server half | reactor + arenas | not shipped; needs tier-3 host services |
| `rt:net/client` | `rt-net-client` | client half | reactor + arenas | not shipped; needs tier-3 host services |
| `rt:net/server` | `rt-net-server` | server half | reactor + arenas | not shipped; needs tier-3 host services |
| `rt:quic` | `rt-quic` | 7 | reactor | not shipped; needs tier-3 host services |
| `rt:stun` / `rt:turn` | `rt-stun` | 14 | reactor | not shipped; needs tier-3 host services |
| `rt:cells` | `rt-cells` | 40 | SQLite + signals | not shipped; SQLite needs tier 2, watches tier 3 |
| `rt:bus` | `rt-bus` | 9 | reactor + signal publish | not shipped; needs tier-3 host services |
| `rt:io`, `rt:os`, `rt:proc` | base crates | 47 | reactor + signals | not shipped; needs tier-3 host services |
| `rt:async` | `rt-async` | 11 | per-runtime maps | deferred ABI ready; 2 ops still wait on the reactor |
| `rt:workers` | `rt-workers` | 13 | host cells + role config | not shipped; needs tier 3 + tier 4 |

`op_web_random` stays in core: the runtime's own bootstrap mints a client id
before any app module loads, so it is not a capability an app can be denied.
The same is true of `op_web_hardware_concurrency`, `op_web_navigator`, the Web
Locks and `localStorage`, which need the runtime's state directory and tick.

A module that depends on another module-bearing crate cannot link it: a
`#[no_mangle]` table in an rlib is pulled into every cdylib that links it, so
two tables collide. `rt-os` therefore gates its table behind the `plugin`
feature, and `scripts/modules.sh` builds each module in its own cargo
invocation.

A module is a capability that can ship separately from the runtime: a `cdylib`
exporting one op table under one `rt:` specifier. The runtime ships the engine
and the core crates; a module adds ops to a build without being linked into it.

## Installing a set: `rt:all` and virtual packages

`rt:all` is a specifier the installer understands and the runtime does not. It
expands to every module the source manifest carries, so a node gets a complete
installation with one command:

```sh
jsrex add rt:all --from https://host/jsrex/44964950
```

It is deliberately not a module: there is no `librt_all.so` and no op, so a
compiled program still gets only the capabilities its imports name. `rt:all` is
install-time convenience, not a runtime grant.

A `package` line in the manifest names a specifier that stands for several
modules and has no file of its own:

```
package rt:http rt:http/client rt:http/server
```

The installer expands it (`jsrex add rt:http` installs both halves), and the
loader never sees the name. Packages are only written when every member is
present in the release, so a package install cannot half-succeed. `rt:net`
declares the same client/server pair.

## A release artifact, not a build

On a user's machine a module is never compiled. It arrives as a `.so` beside the
binary, in `modules/`, with a `modules.manifest` next to it (or in a directory
named by `$JSREX_MODULES`). The module and the runtime are built together by
`scripts/modules.sh` with the same `JREX_BUILD_ID`, so a release is a matched
set rather than a binary plus whatever library happens to be installed.

This is why the build id is not advisory. `tasks/release-artifacts.sh` exports
`JREX_BUILD_ID` from `git rev-parse --short HEAD` before compiling either side;
a module built against a different commit is rejected at load, before any op
runs.

## The `rt:` specifier

A module is addressed by a single `rt:` specifier (`rt:demo`, `rt:systemd`,
`rt:gpu`). The specifier is the module's identity in the manifest, in the
loader, and in error messages. It is not a Rust crate name and not an import
path: JS reaches a module's ops through `core.op("op_…")` exactly as it reaches
a built-in op.

There is no separate "module not installed" error path. A module that is absent
simply never registered its ops, so the first call to one of them throws the
runtime's ordinary unknown-op error, `jsrex: unknown op …`. Calls to a missing
module and calls to a typo fail the same way, and the JS surface does not need
to know whether a capability is loaded.

## The ABI

A module exports a single `#[no_mangle] static jsrex_plugin_v1: PluginV1` (the
symbol is `jsrex_plugin_v1`). The table declares the ABI version, the build id,
the `rt:` specifier, and an array of `OpDesc { name, func, fast, fast_sig,
  deferred }`.
Each op receives arguments already decoded by the host as tagged `Arg`s and
writes a tagged `Out`; the tags cover unit, bool, u32, f64, string, bytes, JSON
and error. An op may also declare a fast signature (`FAST_U32_U32`,
`FAST_U32_F64_F64`, `FAST_U32`) and point at a function with that V8 fast-call
shape. The runtime then builds a `CFunctionInfo` exactly as `#[op2(fast)]` would,
so a hot module op takes the direct fast path (measured at ~3.6 ns/call on V8,
the same range as a compiled-in fast op).
Strings and byte buffers returned in `Out` point into the module's thread-local
scratch and are copied by the host before the next call, so the module keeps
ownership of its memory. `KIND_SHARED_BUFFER` is the exception: the module owns
a region for the life of the process and the host wraps it in a
`SharedArrayBuffer` without copying (the shape `rt:bus` uses for its arena).

`PluginV1::init` receives a `*const HostV1 { abi, log, complete, instance,
set_bus_member }`. `instance()` is the runtime id on this thread, so a module
keys per-runtime state by it rather than assuming one runtime per thread.
`set_bus_member(member)` registers a bus membership with the loop, which then
parks on arrivals instead of falling back to its idle timer. `complete(task,
&out)` is the deferred-op callback described below.

There is no negotiation. The ABI version guards against an incompatible layout,
but a module is pinned to the exact runtime build anyway: the manifest records a
`build_id` and the `sha256` of every `.so`, and the loader checks the hash
**before** mapping the file, then that the table's build id matches the runtime.
A file that is missing, unreadable, or whose hash does not match is skipped with
a warning; only a manifest whose own `build` line differs from the runtime is
rejected as a whole. Mixing an old module with a new binary is not a
compatibility exercise. The manifest is line-oriented on purpose — no JSON
parser, no registry metadata — so a hand-edited or truncated file is a readable
error.

## Deferred ops

An op that can block or wait is declared with `OpDesc::deferred`, not `slow`.
The host calls `unsafe extern "C" fn(args, count, task)` and immediately returns
a JS promise; the module does the work on its own thread (a worker, a blocking
pool) and calls `HostV1::complete(task, &out)` when it is done. `HostHandle` is
the `Send` wrapper for that table, stored in a `thread_local!` from `init`.

This is what keeps `rt:auth` (PAM can take seconds) and `rt:fcgi` off the event
loop while still being downloadable code. The driving loop resolves the promise
once per tick from `op_core_tasks`; while a task is outstanding the loop is
never considered idle, so a `run_auto` runtime keeps pumping and a `run` runtime
switches to the JS pump until the module's top level resolves.

The ABI version is `2` (the layout gained the `deferred` slot and
`HostV1::complete`); a module built for version 1 is rejected at load.

## Startup loading

Modules are loaded at startup, from `$JSREX_MODULES` if it is set, otherwise
from `modules/` next to the executable. A missing directory or manifest means a
core-only runtime, not an error.

A bad entry does not take the runtime down with it. If a manifest entry's file
is missing or unreadable, or its `sha256` does not match, that entry is skipped
with a warning; startup continues and the module's ops are simply absent, so
calling one throws the ordinary unknown-op error. The manifest's own `build` line
still has to match the runtime, and the installer rejects a mismatched source
before writing anything.

The load has to happen before `JsRuntime::new`: deno_core registers ops when the
runtime is constructed and offers no way to add one afterwards. That constraint
shapes the whole design — the runtime computes the module op table first, folds
it into the same registration pass as the built-in ops, and only then creates
the engine. A module cannot be hot-loaded, and installing one takes a restart.

## The core/module line

The Rust TLS/HTTPS **client** stays in core: `rt-net`, `rt-http` and `rt-quic`
are always present, because they are the transport underneath everything else
and cannot be moved without changing what the runtime is. Everything else is a
candidate for a module, including capabilities that already exist as crates.
`rt:auth` looked unmoveable while the ABI was synchronous: a PAM stack can take
seconds, so running the check in the op would stall the event loop. The deferred
ABI removed that objection. `rt:auth` verifies on a module worker thread and
resolves the promise through `HostV1::complete`, so it ships as a module.

A capability may split into separate modules with separate crates and separate
`.so`s. HTTP is the worked example: `rt:http/client` maps to the
`rt-http-client` crate and `rt:http/server` to the `rt-http-server` crate (both
over `rt-http-common`). The specifier `rt:http` is a **virtual package** that
requires both halves; it has no `.so` of its own and no ops, and installing it
is installing the two modules. This keeps a client-only deployment from
carrying the server's code and gives the loader a precise set of files to pin.
`rt-net` is split the same way (`rt-net-common`, `rt-net-client`,
`rt-net-server`); the facade crate keeps the old public API so consumers do not
change.

## Distribution

Modules move through the existing release path first: `tasks/release-artifacts.sh`
builds both binaries, calls `scripts/modules.sh release <out>`, and appends every
staged `.so` and the manifest to `SHA256SUMS`. `jsrex deploy engine` then ships
that directory as a unit.

Installing on another machine is the CLI's job, not the runtime's:

```sh
jsrex add rt:gpu --from https://host/jsrex/44964950
jsrex add rt:gpu rt:audio --tui --from https://host/jsrex/44964950
JSREX_MODULES_URL=https://host/jsrex/44964950 jsrex add rt:gpu rt:audio
jsrex upgrade --from https://host/jsrex/44964950
```

`jsrex upgrade` refreshes an installation in place: it rewrites the manifest's
`build` line to the running binary's build id, rehashes every installed file, and
drops entries whose file has disappeared. With `--from DIR` it reinstalls the
already-installed selection from that directory, and `--from URL` (or
`JSREX_MODULES_URL`) downloads the selection from the release instead. It never
adds a module that was not installed.

`jsrex modules --remote --from https://host/jsrex/44964950` lists what the
source offers without writing anything.

`--from` (or `JSREX_MODULES_URL`) points at an HTTP(S) directory containing
`modules.manifest` and the `.so` files. The download runs inside the runtime, so
it uses the same TLS/`fetch` stack as everything else, and it streams the body.
Every file is hashed before it is moved into place, and a download is written to
a temporary name and `rename`d over the target: a running process may have the
old `.so` mapped, and truncating it in place would be a crash. The manifest's
`build_id` must equal the runtime's; a mismatch is rejected before any file is
written. The runtime itself still never downloads anything at startup; it only
reads what the CLI or the release laid down.

### Download dashboard

`--tui` turns an install into one dashboard: every artifact streams in
parallel, each row has its own bar, and the aggregate speed and ETA come from a
scalar Kalman filter (process noise 12, measurement noise 60), so the ETA does
not chase a single slow chunk. The dashboard uses the alternate screen on
`/dev/tty`, restores it on exit, and falls back to plain line output when stdout
is not a terminal. `JSREX_TUI=1` forces it for scripts and the smoke test.

`jsrex deploy engine` ships a full installation: the V8 binary and every
module. The artifact stage builds the engine with `JREX_BUILD_ID` set to the
deployed ref's short SHA, then builds the modules for the same target triple with
`cargo zigbuild` at the same glibc floor, into `<out>/jsrex-<arch>.modules`. The
install script creates `<bindir>`, replaces `<bindir>/modules` as a unit (owned
by the service user), swaps the binary and restarts the unit. Cross-arch nodes
build their own modules for that triple; nothing is skipped.

## Compiled programs are the sandbox

`jsrex compile` records the `rt:` modules an app can reach in a
`__jsrex_modules__` table inside the bundle. It starts from the app's own
sources, then walks the embedded runtime modules transitively: `rt:std` resolves
to `js/rt/std.js`, whose relative imports reach `js/rt/ffi.js` and the rest of
the surface, and every module it reaches is recorded. The scan uses the compiled-in
`js/rt` table, so it is independent of the caller's working directory and never
picks up a checkout that happens to be nearby.

The runtime reads that table before constructing the engine and loads only
plugins whose specifier is listed (prefix-aware, so `rt:http` permits
`rt:http/server`). An app that did not import `rt:gpu` cannot use it even when
the host has it installed — the op is simply absent and the call throws the
ordinary unknown-op error. A binary that is not compiled has no table and loads
every installed module, which is the dev and release-runtime behaviour.

**`jsrex compile` does not bundle `.so` files.** A compiled binary still
discovers its modules from `$JSREX_MODULES` if set, otherwise from `modules/`
next to the executable, exactly like the uncompiled runtime. To use modules, a
compiled app must either run beside the installation's `modules/` directory or
be started with `JSREX_MODULES` pointing at one; without that it is a core-only
runtime and the allowlist has nothing to enable.

## Adding a module

1. Make the capability an engine-free crate. It may depend on base crates, but
   never on `deno_core` or a JS engine: exactly one runtime owns the process's
   V8, and modules are plain Rust.
2. Set `crate-type = ["rlib", "cdylib"]` in its `Cargo.toml` (the `rlib` keeps
   it usable as a normal dependency, as `rt-systemd` is), and add a `build.rs`
   that prints `cargo:rustc-env=JREX_BUILD_ID=…` from the environment (as
   `rt-core` and `rt-plugin-demo` do).
3. Export the table: define the ops, the `OpDesc` array, and the
   `jsrex_plugin_v1` static with the crate's `rt:` specifier and build id. Use
   `OpDesc::slow`, `OpDesc::with_fast` for a hot op with a fast signature, or
   `OpDesc::deferred` for an op that finishes on a module thread and calls
   `HostV1::complete`.
4. Add one line to the table in `scripts/modules.sh` — `<crate> <specifier>
   [features]`. The script derives the artifact name (`lib<crate with _>.so`),
   copies it, hashes it, and the manifest entry is generated from that line. A
   comma-separated feature list is passed as `--features`, so one cargo
   invocation still builds the whole set (`rt-os rt:desktop desktop,plugin`).
   If the crate is also linked by another module-bearing crate, gate its table
   behind a Cargo feature and enable it only in that one line: a
   `#[no_mangle]` table in an rlib is pulled into every cdylib that links it,
   and two tables collide at link time (`rt-os`'s `plugin` feature is the
   worked example).
5. If the capability has halves, add a `package` line to the script's package
table; it is written to the manifest only when every member staged a `.so`.
6. Test through the loader (`rt-plugin` with the `loader` feature) so the crate
   is exercised as a file, hash check and all.

## What cannot be a module

Nothing is structurally excluded any more. The earlier answer was "an extension
cannot be added after `JsRuntime::new`", which is true — but an extension is
only ops plus a `state.put(…)`. Ops come from the plugin table, and the state
becomes a module thread-local (or, for two runtimes on one thread, a map keyed
by the host's `instance()`). That is exactly how `rt:ui` moved: it had a
`deno_core` extension only because it put a channel into `OpState`.

What stays linked is not a capability but engine plumbing: the ESM loader, the
reactor and arenas (tier-3 modules borrow them), and the worker body host, which
constructs another `Runtime`. See [module-split.md](./module-split.md).
