# Test runner

`jsrex test` runs ESM test files with Jest/Bun-style APIs and native,
loader-level mocking. No transform step and no userland module wrapper: the
runtime links the graph, so a mock replaces a module before its source is
evaluated.

```js
import { describe, test, it, expect, fn, spyOn, mock } from 'test:runner'

describe('User module', () => {
  test('fetches a user', async () => {
    const user = await getUser(1)
    expect(user.name).toBe('Alice')
  })
})
```

## Command

```
jsrex test [path...] [--serial | -j N] [--bail] [--update]
           [--filter TEXT] [--below SIZE] [--reporter NAME]
           [--timeout MS] [--json] [--timings] [--all-modules]
```

* With no paths, every `*.test.{js,mjs,jsx}` and `*.spec.*` under the project is
  discovered (`node_modules`, `vendor`, `target`, `.git` and `.worktrees` are
  skipped).
* A path may be a file, a directory, or a shell-style glob (`*`, `?`, `**`,
  `[...]`). Globs are quoted so the runner expands them, and an explicit file
  runs even when its name does not match the discovery patterns:

  ```sh
  jsrex test js/test/net.smoke.js              # one file
  jsrex test js/test                           # a directory, recursively
  jsrex test 'js/test/**/*.smoke.js'           # every smoke suite
  jsrex test 'js/test/fixtures/runner/*.test.*' # the runner's own fixtures
  ```

* `test:runner` also exports `assert`, a Node-assert-compatible facade for suites
  ported from `node:assert` (see [Assertions](#assertions)); new tests should
  use `expect` directly.
* **Isolation is a process boundary.** Each test file runs in a fresh `jsrex`
  process, so module caches, `mock.module` registrations, globals and snapshots
  cannot leak between files.
* **The engine loop is driven for you.** A file may start a real listener
  (`serve`, `deployServe`) at module scope or in a hook and `fetch` it from a
  test; the runner pumps the reactor until the report is finished. A suite that
  replaces `globalThis.core` with a mock is left alone — nothing is pumped
  through a bridge the bootstrap did not install.
* **Parallel by default.** Up to `available_parallelism()` files run at once.
  `--serial` (or `-j 1`) is the only sequential mode; the two flags conflict.
* `--bail` stops after the first failing test, both inside a file and across
  files.
* `--filter TEXT` selects tests by full name (`describe > nested > test`).
* `--update` rewrites snapshot files instead of comparing.
* `--timeout MS` overrides the per-test kill budget. Without it, each test gets
  its size budget with a 5 s floor (see [Slow tests](#slow-tests-and-hangs)).

Exit status is non-zero when any test fails or a file cannot be loaded.

## Per-directory environment

A worker's imports are linked before any test code runs, so a suite that needs
an environment variable can only get it from the parent. Put a
`jsrex.test.json` next to the tests:

```json
{ "env": { "AUTH_MEMORY": "1", "GIT_FCGI": "0" } }
```

The nearest file above the test — walking up to the directory `jsrex test` was
invoked from — is applied to that file's worker process, so a suite stays
self-contained without a shell wrapper and without leaking into its neighbours.
Only `env` is accepted; a misspelled key is an error, not a no-op.

## Reporters

`--reporter NAME` picks how *progress* is shown. The reporters only report as
files finish; the summary (slow and hung call-outs, then the totals) is always
printed afterwards, so it looks the same whichever reporter you chose. `--json`
replaces both with one document.

| Name | Progress |
| --- | --- |
| `default` | a `PASS`/`FAIL` line per file, with the failure detail underneath it |
| `dot` | one coloured character per test: green `.`, red `F`, yellow `s`, dim `t`, wrapped at 78 columns |
| `verbose` | every test on its own line with its duration and a slow marker |

```sh
jsrex test --reporter=dot
jsrex test --reporter=verbose js/test/net.smoke.js
```

Everything is printed by the parent, in completion order, through one lock: a
parallel run still produces a single clean stream. The dot reporter writes each
symbol as its file reports rather than streaming tests from the worker — one
worker's stdout carries exactly one JSON report, which is what keeps output
interleaved-free.

## Lifecycle

`describe`, `test`/`it`, and `beforeAll`/`afterAll`/`beforeEach`/`afterEach`
nest naturally. Hooks run in registration order; `afterEach` and `afterAll`
still run after a failure.

Modifiers: `test.skip`, `test.only`, `test.todo`, `test.concurrent`, and the
same set on `describe` except `concurrent`. `concurrent` tests in one suite
overlap; everything else is sequential inside a file.

A test with no body, or `test.todo`, reports as **todo** and is not executed.
`only` at any depth restricts the file to the marked tests and the descendants
of a marked suite.

## Test sizes

Tests default to `xxs`. A size is chained off the registration result, so it
reads as a property of the thing it describes:

```js
import { describe, test, expect } from 'test:runner'

describe('codec', () => {
  test('round-trips a 128 MiB corpus', async () => {
    expect(await roundTrip(corpus)).toBe(corpus)
  })
}).size('l')

test('decodes a chunk', () => {
  expect(decode(chunk)).toHaveLength(3)
}).size('xs')
```

`describe(...).size(...)` covers every test in that suite that does not declare
its own size (nested suites inherit too); `test(...).size(...)` sizes one test.
The call can come after the body because sizes resolve at run time, not at
registration.

Sizes are `xxs`, `xs`, `s`, `m`, `l`, `xl`. A size is a claim on the machine,
measured in `xxs` workers: `xs` is 2, `s` 4, `m` 8, `l` 16, `xl` 32. The
scheduler's capacity is `--jobs` (all cores by default), so on eight cores an
`m` file runs alone while eight `xxs` files share the run; a file heavier than
the whole capacity still runs, alone. Reading the size costs no test execution:
the parent scans the file's source for a literal `.size('…')` call before
spawning it, which is why `describe(...).size('l')` must stay literal — a
computed argument falls back to `xxs` for scheduling.

`--below SIZE` runs only tests at or below that size (inclusive); heavier tests
report as **skipped**, so the summary still accounts for them. Parse errors and
unknown sizes are reported. `--json` carries a `size` on every test and on each
file's report, where it is the heaviest test that actually ran (or the heaviest
declared one when the whole file was skipped).

## Slow tests and hangs

A size is also the test's time budget, and exceeding it is reported rather than
ignored:

| Size | Slots | Budget |
| --- | --- | --- |
| `xxs` | 1 | 2 s |
| `xs` | 2 | 2 s |
| `s` | 4 | 2 s |
| `m` | 8 | 5 s |
| `l` | 16 | 10 s |
| `xl` | 32 | 30 s |

A test that runs past its budget still passes, but the run says so:

```
Slow tests  1 over the size budget
  ! 3.2s  (xxs budget 2.0s)  js/test/codec.test.js > codec > encodes a corpus
```

Three things are bounded by that table, so nothing can stall a run silently:

* **Test bodies and hooks.** `beforeEach`, `afterEach`, `beforeAll` and
  `afterAll` share the per-test budget, not just the test body. A hook that
  never settles fails as `<suite > beforeAll> (timed out)` instead of hanging the
  worker.
* **The size, not the clock.** The default kill budget is `max(5 s, budget)`, so
  an `xl` test gets 30 s while an `xxs` test stays at 5 s. `--timeout MS`
  replaces that with one explicit budget for every test, whatever its size.
* **Module evaluation.** A top-level `await` (or an import) that never settles is
  cut off after 30 s by the engine, because no test has started yet and the JS
  harness cannot time out something it has not reached.
* **A server the suite forgot to close.** The reactor pump stops when the report
  is taken, so a listener left open cannot keep the worker alive.

Timeouts are called out twice: the failing test is labelled `(timed out)` and
the summary adds a `Hangs  N timed out` line. `--json` reports `slow` and
`timedOut` per test plus `slow`/`timedOut` counts, so CI can fail a build on
either without scraping text.

## Assertions

`expect(value)` supports `.not`, `.resolves` and `.rejects`.

```
toBe  toEqual  toStrictEqual
toBeTruthy  toBeFalsy  toBeNull  toBeUndefined  toBeDefined  toBeNaN
toBeInstanceOf  toContain  toHaveLength  toHaveProperty  toMatch
toBeGreaterThan  toBeGreaterThanOrEqual  toBeLessThan  toBeLessThanOrEqual
toBeCloseTo  toThrow  toMatchSnapshot  toThrowErrorMatchingSnapshot
toHaveBeenCalled  toHaveBeenCalledTimes  toHaveBeenCalledWith
toHaveBeenLastCalledWith
```

`toEqual` ignores `undefined` properties and prototypes; `toStrictEqual` checks
both, plus sparse arrays and symbol keys. Failures carry a Jest-style
`- Expected` / `+ Received` line diff; stack frames inside the runner are
removed, so the first frame points at the test or the code under test.

Snapshots are stored next to the file, in `<test-file>.snap`, keyed by the test
name and the snapshot order. `--update` rewrites them.

`test:runner` also exports `assert`, a Node-assert-compatible facade
(`equal`/`strictEqual`, `deepEqual`/`deepStrictEqual`, `ok`, `match`,
`throws`, `rejects`, …). It exists so the historical smoke suites could move
off `node:assert` mechanically; new tests should use `expect` directly.

## Spies

```js
const load = fn().mockResolvedValue({ id: 1 })
const spy = spyOn(clock, 'now').mockReturnValue(42)
spy.mockRestore()
```

`fn()` records `mock.calls`, `mock.results`, `mock.instances` and invocation
order, and offers `mockReturnValue`, `mockReturnValueOnce`,
`mockResolvedValue`, `mockRejectedValue`, `mockImplementation`,
`mockImplementationOnce`, `mockClear`, `mockReset` and `mockRestore`.
`spyOn(object, key)` installs a spy over a data property or getter and restores
the original descriptor.

## Module mocking

```js
import { mock, fn } from 'test:runner'
import { userName } from './payment.js'

mock.module('./api.js', () => ({
  fetchUser: fn().mockResolvedValue({ id: 1, name: 'Alice' }),
}))

test('uses the fake API', async () => {
  expect(await userName(1)).toBe('Alice')
})
```

### Why the call is hoisted

Static `import` bindings are linked before the test file's body runs, so a
`mock.module` call placed in the body would be too late. Before evaluating the
test module, the runtime parses it, extracts every `mock.module('<literal>',
factory)` call into a generated prelude, and evaluates that prelude first. Each
factory runs once; its returned object's own keys become the mocked module's
export names.

This mirrors Jest's restriction: **a factory must be self-contained.** It may
use `fn`, `spyOn`, `mock`, `expect`, its `importOriginal` parameter, and
literals/globals, but it cannot close over values imported or declared in the
test file. Factories run eagerly, once, before the graph links — not lazily on
first import — so a factory must not depend on state a test establishes. The
runner reports a clear error when a factory throws.

The specifier must be a string literal to be hoisted. A non-literal call still
works at runtime for modules imported *later* via dynamic `import()`, but it
cannot rewrite an already-linked static import.

### Partial mocks

```js
mock.module('./utils.js', async (importOriginal) => {
  const actual = await importOriginal()
  return { ...actual, label: () => 'mocked-label' }
})
```

The original is loaded under a separate `?jsrex_original=1` identity, so it is
not served the proxy, and the mock's own re-exports stay real except where the
factory overrides them.

### Export shape and live bindings

The proxy exports exactly the keys the factory returned. Importing a name the
factory did not provide is an ESM link error naming that export — the mock has
explicitly replaced the module's interface. Object values are shared, so
mutating a mocked object is visible; reassigning a mocked export binding after
evaluation is not, because ESM bindings are immutable. Keep live state inside an
object or a function closure.

### Cycles and isolation

A mocked module is a proxy; it does not evaluate the original and therefore
does not create a cycle back into the importer. `importOriginal()` participates
in the normal ESM cycle algorithm. Mocks are per runtime, and the CLI runs one
file per process, so a mock in `a.test.js` never affects `b.test.js` — even when
they run at the same time.

## Performance

The runner does not spawn a JS runtime per test file through a generic CLI: the
worker mode is a hidden argv path in the same binary, so each file pays process
startup and one V8 isolate, then executes. The parent schedules files across all
available cores and renders a single report, which keeps output free of
interleaved worker writes.

A worker loads only the native modules its file can reach. The parent walks the
import graph from the test file with the same resolver the runtime uses and
stages a manifest holding just the modules whose op prefixes or globals appear
in that graph, so a file that never touches `rt:gpui` does not pay its load.
Two specifiers are always loaded: `rt:web`, because boot publishes `crypto` as a
global, and any module this build does not recognise, so an unknown module keeps
working. `--all-modules` turns the elision off for a file that reaches a module
in a way the scan cannot see (a computed import, an op name built at runtime).

`--timings` prints one line per file — wall, setup and test time, slowest first —
after the summary. Use it when a run is slower than the sum of its tests.
