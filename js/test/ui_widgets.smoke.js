// Smoke test for the shared widget API and its backend-neutral scene builders.
// Pure JS: no window is opened and no native module is required.

import { test, assert } from 'test:runner'
import * as ui from 'rt:ui'
import * as gpui from 'rt:ui/gpui'
import { toHtml, toNative, toWindowOptions } from '../rt/ui/scene.js'

const WIDGETS = ['Button', 'Column', 'Divider', 'Label', 'Row', 'Spacer']

const tree_of = (m) =>
  m.Column(
    { gap: 8 },
    m.Row({ gap: 4 }, m.Label({ text: 'hi', bold: true }), m.Spacer()),
    m.Button({ label: 'go' }),
    m.Divider(),
  )

test('rt:ui and rt:ui/gpui export the same widgets', () => {
  for (const name of WIDGETS) {
    assert.equal(typeof ui[name], 'function', `${name} from rt:ui`)
    assert.equal(typeof gpui[name], 'function', `${name} from rt:ui/gpui`)
  }
  assert.equal(typeof ui.Window, 'function')
  assert.equal(typeof gpui.Window, 'function')
})

test('both backends build identical plain trees', () => {
  assert.deepEqual(tree_of(ui), tree_of(gpui))
})

test('nested children arrays flatten and undefined props drop', () => {
  const tree = ui.Column(
    { gap: undefined },
    [ui.Label({ text: 'a' }), [null, false]],
    ui.Label({ text: 'b' }),
  )
  assert.equal(tree.children.length, 2)
  assert.equal('gap' in tree, false)
  assert.deepEqual(ui.Label({ text: 'x', color: undefined }), { kind: 'label', text: 'x' })
})

test('toNative assigns numeric ids, strips functions and stays JSON-clean', () => {
  const click = () => {}
  const tree = ui.Column(
    {},
    ui.Button({ label: 'one', onClick: click }),
    ui.Button({ label: 'two' }),
  )
  const { scene, handlers } = toNative(tree)
  const button = scene.children[0]
  assert.equal(Number.isInteger(button.id), true)
  assert.equal('onClick' in button, false)
  assert.equal(handlers.get(button.id), click)
  assert.equal(handlers.size, 1)
  assert.equal('id' in scene.children[1], false)
  assert.doesNotThrow(() => JSON.stringify(scene))
})

test('toNative rejects unknown node kinds', () => {
  assert.throws(() => toNative({ kind: 'canvas' }), /unknown scene node kind/)
})

test('toHtml escapes text and emits a button id', () => {
  const out = toHtml(
    ui.Column({ gap: 4 }, ui.Label({ text: 'a<b&c' }), ui.Button({ label: 'go' })),
  )
  assert.ok(out.includes('a&lt;b&amp;c'), out)
  assert.ok(!out.includes('a<b&c'), out)
  assert.match(out, /<button data-jsrex-id="\d+"/)
})

test('window options omit an absent background instead of sending null', () => {
  const defaults = toWindowOptions({ title: 'x' })
  assert.equal('background' in defaults, false)
  assert.equal(defaults.title, 'x')
  assert.equal(toWindowOptions({ background: '#101418' }).background, '#101418')
})

test('toHtml with a bridge embeds the message handler and keeps ids', () => {
  const { scene } = toNative(ui.Column({}, ui.Button({ label: 'go', onClick: () => {} })))
  const out = toHtml(scene, { bridge: true })
  assert.match(out, /<button data-jsrex-id="\d+"/)
  assert.ok(out.includes('messageHandlers.jsrex'), out)
  assert.ok(out.startsWith('<!doctype html>'), out)
})

test('toHtml renders flex containers with inline styles', () => {
  const out = toHtml(ui.Row({ gap: 6, align: 'center', justify: 'between' }))
  assert.ok(out.includes('display:flex'), out)
  assert.ok(out.includes('flex-direction:row'), out)
  assert.ok(out.includes('gap:6px'), out)
  assert.ok(out.includes('align-items:center'), out)
  assert.ok(out.includes('justify-content:space-between'), out)
})
