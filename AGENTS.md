# AGENTS.md — jsrex coding conventions

The house style, distilled from the FEMTA and libertube guides and adapted to a
runtime that is **Rust underneath, plain JavaScript on top**. When in doubt, the
smaller, flatter, more boring file wins.

> jsrex is Rust + plain JS (ESM). No TypeScript, ever. The JS surface is what a
> user writes; the Rust crates are the engine.

---

## 1. The non-negotiables

1. **Small files, single responsibility.** One file does one thing. Ideal
   ~150 lines; **hard cap ~400**. Past that, the file has two concerns — split
   it, don't add a banner comment.
2. **Flat modules over grand abstractions.** Free functions and plain records
   over deep `impl` towers. State lives in a struct threaded through functions,
   not in a god-object.
3. **The 5-line rule.** A function body fits in ~5 lines. Logic functions are
   thin orchestrators that decide, then call named helpers.
4. **Zero comments.** A comment means the code is not self-explanatory — rename,
   extract, or restructure. The only survivors explain a _why_ the code cannot
   express: a wire-format contract, a determinism requirement, a safety
   invariant, a cross-module gotcha.
5. **DRY as if it mattered.** If two sites need the same computation, one
   function serves both. Extract instead of copy-paste.
6. **YAGNI: no dead code.** Unused imports, unused exports, compat shims,
   commented-out code — delete. Git carries the past.
7. **Net-negative changesets.** Deleting legacy beats adding files; refactoring
   beats rewriting. A new file must replace something larger.
8. **Strict separation.** `crates/rt-signals` and `crates/rt-ring` are the base
   and depend on no other internal crate. Base crates expose plain-Rust APIs;
   **only `rt-core` registers ops with the engine.** The JS surface (`js/rt/*`)
   reaches native code only through `core.op(name, ...args)`.

## 2. Frozen invariants (do not regress these)

- **Zero-copy (ADR-0002, CONTRACTS §7).** Kernel → JS payloads move as `BufRef`s
  into arenas exposed to V8 once; JS gets `Uint8Array` views. Any copy is
  explicit, named, and off the hot path.
- **One CQ drain ⇒ one effect flush (CONTRACTS §4).** Native sources never wake
  JS one event at a time; updates land in one `batch()` per tick.
- **`op_*_drain` naming**, per-track op prefixes (CONTRACTS §2). No new prefix
  without editing the contract.
- **No `unwrap`/`expect`/`panic!` in library code.** Errors are values.

## 3. Rust style

| Kind | Convention |
| --- | --- |
| Types / traits / enums | `PascalCase` |
| Functions, methods, vars | `snake_case` |
| Constants / statics | `SCREAMING_SNAKE_CASE` |
| Modules / files | `snake_case`, one concern |

- **Errors are values.** Return `io::Result<T>` / a crate `Error`; propagate with
  `?`. `unwrap`/`expect`/`panic!`/`unreachable!` are forbidden in library code
  (tests may use them to assert).
- **Let inference work.** Annotate exported signatures and non-obvious
  parameters; never annotate what inference already nails.
- **`function`/`fn` before its callee.** Module shape, top to bottom: imports →
  consts/lets (largest first; a const that reads another must come after it) →
  **exported entry points** → supporting functions **in call order** → type
  aliases last.
- **No `Box<dyn …>` where a concrete type or an enum does.** Prefer enums over
  trait objects for closed sets.
- **Keep `unsafe` tiny and justified.** Every `unsafe` block carries a SAFETY
  comment stating the invariant it relies on; `#![deny(unsafe_op_in_unsafe_fn)]`
  where practical.

### The god-file problem (why this doc exists)

`rt-core`'s engine module once grew to ~4,600 lines doing five jobs: op
registration, the bootstrap JS, the `NetServer`, arena→V8 bridging, and every
`op_*` handler. It is now `engine/mod.rs` plus `engine/ops/*.rs`,
`engine/server/`, `engine/arena.rs` and `engine/boot.rs`. The same split keeps
`rt-http`'s server (`conn`, `stream`, `stream_body`, `stream_stage`, `tick`,
`tx`, `pump`, `close`, `handoff`, `ktls`) and `rt-ring`'s reactor
(`reactor/{submit,wait,accessors}.rs`) readable.

The lesson outlives the files: a module that needs five headings is five
modules. A module over ~400 lines is the same violation as a function over 5.

## 4. JavaScript style (the `js/rt/*` surface)

| Rule | Value |
| --- | --- |
| Language | Pure ESM JavaScript, **no TypeScript** |
| Indentation | 2 spaces |
| Quotes | single `'…'` |
| Semicolons | none (ASI) |
| Line width | 120 |
| Exports | named only — **no default exports** |
| Functions | arrow expressions by default; `export async function` for entry points |

- **Reads flat.** Module-scope helpers over inner functions; one line, one
  purpose (`const req = to_request(x)` then `handle(req)`, never
  `handle(to_request(x))`).
- **No braces on single-statement bodies.** Guard clauses with early returns
  over nesting.
- **Speaking names, no magic values.** `BODYLESS_METHODS`, `LISTEN_ALL`.
- **Destructure at point of use**; extract primitives directly, no intermediate
  objects the JIT must track.
- **Modern idioms.** `for await (const chunk of body)`; `Promise.withResolvers()`
  over `new Promise((resolve, reject) => …)`; `??`/`||` for defaults.

### Error handling — never `try/catch` as control flow

`try/catch` is reserved for atomicity, crash recovery, and module loading.
Everywhere else, **errors become values** via `.catch(handler)` with **named**
degenerate handlers (never an anonymous `.catch(() => {})`):

```js
const the_error = (e) => e
const as_empty = () => ''
const noop = () => {}

const value = await risky().catch(the_error)
if (value instanceof Error) return response_500(value.message)

const items = await readDir(path).catch(() => [])
// safe to iterate
```

External-API exceptions are **hidden inside the wrapper**, not pushed to callers:
`const is_directory = (p) => stat(p).then((s) => s.isDirectory()).catch(() => false)`.

## 5. The dev cycle (canonical)

Run these, in this order, and keep each inside its budget.

| step | command | budget |
| --- | --- | --- |
| build | `cargo build --workspace --all-targets` | 36 s cold, <1 s warm, 6 s after touching `rt-core` |
| Rust gate | `sh scripts/test.sh` | ~25 s |
| engine gate | `cargo test -p rt-core --features engine` | ~17 s |
| JS gate | `jsrex test 'js/test/**/*.smoke.js'` | ~1 s (742 tests) |
| release | `JREX_BUILD_ID=$(git rev-parse --short HEAD) cargo build --release -p rt-cli` then `sh scripts/modules.sh release target/release` | ~40 s |

What keeps the budgets honest:

- **`scripts/test.sh` is the Rust gate.** cargo runs one test binary at a time;
  this asks for the same binaries and runs them on a pool (4 workers × 8 threads).
  `-p <crate>` narrows it, `--filter <text>` picks tests. `cargo test -p <crate>`
  still works, it is just one binary at a time.
- **`RUST_TEST_THREADS=8` is a ceiling, not a preference.** Engine tests boot one
  V8 isolate each; above that the reactor starves the sockets and streaming tests
  truncate instead of failing honestly. It lives in `.cargo/config.toml`.
- **Never put `rustflags` in `.cargo/config.toml`.** cargo folds them into every
  crate's fingerprint, so the next release build becomes a from-scratch LTO
  rebuild (15 min). Dev speed comes from `[profile.dev]`/`[profile.test]`.
- **Stage modules for the binary that loads them.** `scripts/modules.sh debug`
  stamps `dev`, the id a dev binary calls itself; `release` stamps the commit. A
  mismatch makes the loader skip every module, and the JS suite loses the six
  files that need native ones. Restage after `cargo clean`.
- **`jsrex test` loads only what a file can reach** (`--all-modules` opts out,
  `--timings` shows where the wall time went). A missing module must fail the
  test that needs it, never the run.

If you touch a file, its diagnostics are yours. Pre-existing failures are never an
excuse to leave the gate red.

## 6. Tests reflect the current engine

A test that asserts the obvious, or a contract the engine has since replaced, is
dead weight — delete it. When code dies, its tests die with it. `tests/` mirrors
the live engine: integration tests boot the real daemon and drive modules end to
end.

## 7. Commit hygiene (when the user says `COMMIT`)

Conventional-commit headline; body explains **why**, not what. Don't commit work
you weren't asked to; don't fix unrelated bugs in a refactor commit.
