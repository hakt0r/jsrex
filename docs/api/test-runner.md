# `test:runner` — the test framework

The built-in test framework. Files run in their own process; modules, mocks,
globals and snapshots never cross a file boundary. Run them with
[`jsrex test`](../guides/test-runner.md).

```js
import { describe, test, it, expect, beforeEach, afterEach, beforeAll, afterAll, fn, spyOn, mock, assert } from 'test:runner'
```

## Suites and tests

```js
import { describe, test, expect, beforeEach } from 'test:runner'

describe('math', () => {
  beforeEach(() => {
    // per-test setup
  })

  test('adds', () => {
    expect(1 + 1).toBe(2)
  })

  it('is the same as test', () => {
    expect([1, 2]).toContain(2)
  })
})
```

Registration returns the suite/test record, so you can chain modifiers:

```js
describe('network', () => {
  test('serves', async () => { /* ... */ }).size('m')
}).size('l')
```

| Modifier | Meaning |
| --- | --- |
| `.size('xxs'…'xl')` | Resource weight and time budget |
| `.skip()` / `.only()` | Skip / focus |
| `.todo()` | Declare without a body |
| `.timeout(ms)` | Per-test deadline |

Sizes: `xxs`/`xs`/`s` 2 s, `m` 5 s, `l` 10 s, `xl` 30 s. The parent scheduler
reads the literal call before spawning, so an `xl` file runs alone while eight
`xxs` files share the same capacity.

## Hooks

`beforeEach`, `afterEach`, `beforeAll`, `afterAll`. Hooks are scoped to the
suite that registers them.

## `expect`

```js
expect(value).toBe(2)
expect(value).toEqual({ a: 1 })
expect(list).toContain('x')
expect(fn).toThrow(/bad/)
await expect(promise).rejects.toThrow()
expect(value).not.toBeNull()
```

The full matcher set matches the common Jest/Vitest vocabulary
(`toBe`, `toEqual`, `toStrictEqual`, `toBeTruthy`, `toContain`, `toMatch`,
`toHaveLength`, `toHaveProperty`, `toThrow`, `toHaveBeenCalled`, …), with
`.not` and `.resolves`/`.rejects`.

## Mocks

```js
import { fn, spyOn, mock } from 'test:runner'

const cb = fn((x) => x * 2)
cb(3)
expect(cb).toHaveBeenCalledWith(3)

const spy = spyOn(console, 'log')
console.log('x')
expect(spy).toHaveBeenCalledTimes(1)

mock.module('rt:io', () => ({ readFile: async () => new Uint8Array() }))
```

`mock.module(specifier, factory)` is enforced at the loader, not by a shim: the
factory runs before the test's import graph is linked. Because ESM bindings are
immutable, a mock is bound at module evaluation — object mutation is visible,
reassigning the binding is not. `importOriginal()` inside a factory loads the
real source, so partial mocks work.

## `assert`

A Node-assert-compatible facade over `expect` (`equal`, `deepEqual`, `ok`,
`match`, `throws`, `rejects`, …), kept for migrated suites. New tests should use
`expect`.

## Snapshots

`snapshot(value, name = 'snapshot')` compares against a stored file and records
it on first run. Snapshots are per test file.

## Environment

A suite that needs environment variables declares them in `jsrex.test.json`
next to the tests:

```json
{ "env": { "AUTH_MEMORY": "1" } }
```

The nearest file above the test, up to the directory the command ran in, is
applied to that file's worker process.

## Notes

- Files run in parallel by default; `jsrex test --serial` is the only
  one-at-a-time mode.
- A test file may own a real listener: while the harness runs, the engine drives
  the reactor, so `serve` plus `fetch` works without manual pumping.
- A test that never settles is killed and labelled `(timed out)`, including a
  hung `beforeAll`.
- See [the test runner guide](../guides/test-runner.md) for CLI flags and reporters.
