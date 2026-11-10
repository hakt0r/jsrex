# `rt:repl` — the REPL bootstrap

Loaded once by `jsrex repl` before it reads a line. It publishes the `rt:std`
surface on `globalThis` and installs the result printer.

```js
// in a REPL session, no import needed:
serve({ port: 3000 }, () => new Response('hi\n'))
```

## What it does

- Copies every `rt:std` export onto `globalThis` (`serve`, `signal`, `readFile`,
  `Command`, …), writable and configurable.
- Installs `globalThis.__repl.show(value)`, the printer the CLI calls after each
  evaluated line. `undefined` (a declaration or statement) prints nothing.
- Supports top-level `await`; the CLI resolves a promise before printing.

## Notes

- `jsrex repl` is a persistent session, not a file evaluator. `jsrex eval` runs
  one expression without the REPL globals.
- Importing `rt:repl` from an app has no useful effect; it exists for the CLI.
- The published names are exactly the `rt:std` surface — `html` is not among
  them; import it from `rt:ui`.
