use super::support::run_bounded;

/// The WHATWG Console methods added to the boot fragment. Each test boots the
/// real engine, replaces `op_core_print` so output is captured in-isolate, and
/// drives the console end to end.
#[test]
fn console_api() {
    run_bounded("console-api", CONSOLE_JS);
}

const CONSOLE_JS: &str = r#"
const out = []
const err = []
Deno.core.ops.op_core_print = (stream, message) => (stream === 'stderr' ? err : out).push(message)

console.log('hello', 1)
eq(out.at(-1), 'hello 1', 'log joins args with a space')
eq(err.length, 0, 'log does not touch stderr')
console.error('bad')
eq(err.at(-1), 'bad', 'error writes to stderr')

console.count()
console.count()
console.count('x')
console.count('x')
eq(out.at(-4), 'default: 1', 'count defaults to the default label')
eq(out.at(-3), 'default: 2', 'count increments')
eq(out.at(-2), 'x: 1', 'count honours its label')
eq(out.at(-1), 'x: 2', 'count increments per label')
console.countReset('x')
console.count('x')
eq(out.at(-1), 'x: 1', 'countReset zeroes the label')

const before = out.length
console.assert(true, 'silent')
eq(out.length, before, 'assert(true) prints nothing')
console.assert(false, 'boom')
ok(err.at(-1).includes('Assertion failed'), 'assert(false) marks the failure')
ok(err.at(-1).includes('boom'), 'assert(false) carries the data')

console.group('G')
console.log('inside')
console.groupEnd()
console.log('outside')
eq(out.at(-3), 'G', 'group prints its label')
eq(out.at(-2), '  inside', 'group indents subsequent lines')
eq(out.at(-1), 'outside', 'groupEnd restores indentation')

console.dir({ x: 1 })
eq(out.at(-1), '{"x":1}', 'dir stringifies its argument')
console.dirxml('a', 'b')
eq(out.at(-1), 'a b', 'dirxml joins its arguments')

console.table([{ a: 1, b: 2 }, { a: 3, b: 4 }])
const tabular = out.at(-1)
ok(tabular.includes('(index)'), 'table has an index column')
ok(tabular.includes('a') && tabular.includes('b'), 'table derives the object keys')
ok(tabular.includes('3'), 'table renders cell values')

console.time('t')
await new Promise((resolve) => setTimeout(resolve, 10))
console.timeLog('t', 'mid')
ok(/^t: \d+(\.\d+)?ms mid$/.test(out.at(-1)), 'timeLog prints the elapsed time')
console.timeEnd('t')
ok(/^t: \d+(\.\d+)?ms$/.test(out.at(-1)), 'timeEnd prints the elapsed time')
console.timeEnd('missing')
ok(err.at(-1).includes('does not exist'), 'timeEnd on an unknown label warns')

console.trace('here')
ok(err.at(-1).includes('Trace'), 'trace prints a marker')
ok(err.at(-1).includes('here'), 'trace prints the data')

console.clear()
eq(out.at(-1), '\x1b[2J\x1b[H', 'clear emits the ANSI clear sequence')
"#;
