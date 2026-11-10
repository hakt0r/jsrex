// Smoke test for Track J's JS surface (rt:ui).
//
// The headline check proves the *vendored* template + SSR path with no engine
// and no browser:
//
//     render(html`<h1>${'hi'}</h1>`) === '<h1>hi</h1>'
//
// It exercises htm -> preact.h -> preact-render-to-string end to end, all from
// `vendor/`. The webview checks use a mock `globalThis.core` (as the other
// tracks' smokes do) so we assert the surface routes every native access
// through the frozen `core.op` bridge with the right op names and shapes.
// A tiny DOM shim lets us exercise the live `mount()` client path without
// depending on the runtime's DOM implementation.

import { test, assert } from 'test:runner'
import * as ui from '../rt/ui.js';
import { signal } from '../rt/signals.js';


// A mock runtime: records calls, returns canned values keyed by op name.
function installMock() {
  const calls = [];
  globalThis.core = {
    op(name, ...args) {
      calls.push([name, ...args]);
      switch (name) {
        case 'op_ui_webview_open':
          return 1;
        case 'op_ui_webview_events':
          return [];
        default:
          return undefined;
      }
    },
  };
  return calls;
}

// mount() drives Preact's DOM renderer, so install a minimal DOM — just enough
// for a mount + diff. The rest of rt:ui is DOM-free.
function installDom() {
  class Node {
    constructor(type) { this.nodeType = type; this.childNodes = []; this.parentNode = null; }
    get firstChild() { return this.childNodes[0] ?? null; }
    get nextSibling() {
      const p = this.parentNode; if (!p) return null;
      return p.childNodes[p.childNodes.indexOf(this) + 1] ?? null;
    }
    insertBefore(n, ref) {
      if (ref == null) this.childNodes.push(n);
      else this.childNodes.splice(this.childNodes.indexOf(ref), 0, n);
      n.parentNode = this; return n;
    }
    removeChild(n) { const i = this.childNodes.indexOf(n); if (i >= 0) this.childNodes.splice(i, 1); n.parentNode = null; return n; }
    appendChild(n) { return this.insertBefore(n, null); }
    remove() { if (this.parentNode) this.parentNode.removeChild(this); }
    addEventListener() {} removeEventListener() {}
  }
  class El extends Node {
    constructor(tag) { super(1); this.localName = tag; this.tagName = tag.toUpperCase(); this.attributes = []; this.style = {}; }
    setAttribute(k, v) { this.attributes.push({ name: k, value: String(v) }); }
    removeAttribute(k) { this.attributes = this.attributes.filter((a) => a.name !== k); }
    getAttribute(k) { const a = this.attributes.find((a) => a.name === k); return a ? a.value : null; }
  }
  class Text extends Node {
    constructor(data) { super(3); this._data = String(data); }
    get data() { return this._data; }
    set data(v) { this._data = String(v); }
  }
  const document = {
    nodeType: 9,
    createElementNS(_ns, tag) { const e = new El(tag); e.ownerDocument = document; return e; },
    createTextNode(d) { const t = new Text(d); t.ownerDocument = document; return t; },
  };
  globalThis.document = document;
  const root = new El('div');
  root.ownerDocument = document;
  return root;
}

await test('html is an htm tag producing preact vnodes', () => {
  assert.equal(typeof ui.html, 'function');
  const vnode = ui.html`<h1>${'hi'}</h1>`;
  assert.equal(vnode.type, 'h1', 'htm must build through preact.h');
  assert.equal(vnode.props.children, 'hi');
});

await test('SSR: render(html`<h1>${...}</h1>`) -> string (vendored path)', () => {
  const out = ui.render(ui.html`<h1>${'hi'}</h1>`);
  assert.equal(out, '<h1>hi</h1>');
});

await test('SSR: structure, attributes and escaping', () => {
  const out = ui.render(ui.html`<div class="box"><p>${'a<b&c'}</p></div>`);
  assert.equal(out, '<div class="box"><p>a&lt;b&amp;c</p></div>');
});

await test('SSR: a signal read at render time yields its current value', () => {
  const count = signal(0);
  assert.equal(ui.render(ui.html`<span>${count.value}</span>`), '<span>0</span>');
  count.value = 7;
  assert.equal(ui.render(ui.html`<span>${count.value}</span>`), '<span>7</span>');
});

await test('SSR: a signal object interpolates by value', () => {
  // preact-render-to-string recognises signal-shaped values and reads `.value`.
  const count = signal(3);
  assert.equal(ui.render(ui.html`<h1>${count}</h1>`), '<h1>3</h1>');
});

await test('op names are namespaced and frozen', () => {
  assert.ok(Object.isFrozen(ui.OP));
  for (const name of Object.values(ui.OP)) {
    assert.match(name, /^op_ui_/);
  }
  assert.equal(ui.OP.WEBVIEW_OPEN, 'op_ui_webview_open');
  assert.equal(ui.OP.SSR, 'op_ui_ssr');
});

await test('mount is exported and requires a container', () => {
  assert.equal(typeof ui.mount, 'function');
  assert.throws(() => ui.mount(undefined), /requires a container/);
});

await test('mount keeps a signal-rendered page live (one paint per change)', () => {
  const root = installDom();
  const count = signal(0);
  let runs = 0;
  const App = () => { runs++; return ui.html`<h1>${count.value}</h1>`; };
  const handle = ui.mount(root).render(App);
  const text = () => root.childNodes[0].childNodes[0].data;
  assert.equal(text(), '0');
  assert.equal(runs, 1, 'one draw on mount');
  count.value = 1;
  assert.equal(text(), '1', 'a signal change repaints the tree');
  count.value = 5;
  assert.equal(text(), '5');
  assert.equal(runs, 3, 'one component run per signal change');
  handle.dispose();
  assert.equal(root.childNodes.length, 0, 'dispose clears the container');
});

await test('without a runtime, native calls fail loudly', () => {
  globalThis.core = undefined;
  assert.throws(() => ui.webview(), /core\.op is unavailable/);
  assert.throws(() => ui.pack('main.js'), /core\.op is unavailable/);
});

await test('webview routes through core.op with the right names/shapes', () => {
  const calls = installMock();
  const win = ui.webview({ title: 'Hello', width: 800, height: 600 });
  assert.equal(win.id, 1);
  assert.deepEqual(calls.at(-1), [
    'op_ui_webview_open',
    { title: 'Hello', width: 800, height: 600, url: null },
  ]);

  win.loadHtml('<h1>hi</h1>');
  assert.deepEqual(calls.at(-1), ['op_ui_webview_load_html', 1, '<h1>hi</h1>']);

  win.eval('1 + 1');
  assert.deepEqual(calls.at(-1), ['op_ui_webview_eval', 1, '1 + 1']);

  win.setTitle('Renamed');
  assert.deepEqual(calls.at(-1), ['op_ui_webview_title', 1, 'Renamed']);

  // The event stream is a signal, delivered per tick (batch rule).
  assert.deepEqual(win.events.value, []);
  ui.flushWebviews();
  assert.equal(calls.at(-1)[0], 'op_ui_webview_events');

  win.close();
  assert.deepEqual(calls.at(-1), ['op_ui_webview_close', 1]);
});

await test('pack routes through op_ui_pack', () => {
  const calls = installMock();
  ui.pack('main.js', { out: 'app' });
  assert.deepEqual(calls.at(-1), ['op_ui_pack', 'main.js', { out: 'app' }]);
});

globalThis.core = undefined;
