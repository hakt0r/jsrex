// Smoke test for the console sink at the process boundary.
//
// A reader that closes early (`| head -1`) must leave the writer running, not
// abort it. The child is this same jsrex binary, located through `execPath()`
// because a test worker is not dumpable via `/proc/$PPID/exe`.

import { test, assert } from 'test:runner'
import { Command, execPath } from '../rt/process.js'

const shell_quote = (value) => "'" + value.replaceAll("'", "'\\''") + "'"

const pipeline = (code) =>
  'set -o pipefail\n' +
  shell_quote(execPath()) + ' eval ' + shell_quote(code) + ' | head -1\n'

await test('console.log survives a reader that closes the pipe', async () => {
  const code = 'for (let i = 0; i < 50000; i++) console.log("line " + i)'
  const result = await new Command('/bin/bash', { args: ['-c', pipeline(code)] }).output()
  assert.equal(result.code, 0, result.stderr)
})
