// rt:repl — the REPL session setup. `Runtime::repl` loads this once as a side
// module, before it reads a single input line. It publishes the `rt:std`
// surface on `globalThis` so the repl prompt needs no import, and installs
// `globalThis.__repl.show`, the result printer the CLI calls after each
// evaluated line.
//
// `show` receives the completion value of one input (already resolved if the
// input used top-level await). `undefined` — a declaration, a statement — prints
// nothing, matching every other REPL.

import * as std from './std.js'

for (const name of Object.keys(std)) {
  Object.defineProperty(globalThis, name, {
    value: std[name],
    writable: true,
    configurable: true,
  })
}

const show = (value) => {
  if (value === undefined) return
  console.log(value)
}

globalThis.__repl = { show }
