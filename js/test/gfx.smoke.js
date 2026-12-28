import { test, assert } from 'test:runner'
import * as gfx from '../rt/gfx.js'

const install = (handlers = {}) => {
  const calls = []
  globalThis.core = {
    op(name, ...args) {
      calls.push([name, ...args])
      const handler = handlers[name]
      return typeof handler === 'function' ? handler(...args) : undefined
    },
  }
  return calls
}

const dataview = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
const u32 = (bytes, offset) => dataview(bytes).getUint32(offset, true)
const f32 = (bytes, offset) => dataview(bytes).getFloat32(offset, true)
const f32s = (bytes, offset, count) => Array.from({ length: count }, (_, i) => f32(bytes, offset + i * 4))

test('rt:gfx exports the facade, constants, frame builder and mesh generators', () => {
  const names = [
    'available', 'open', 'close', 'quit', 'setFullscreen', 'createMesh', 'destroyMesh',
    'submit', 'pollInput', 'info', 'createFrame', 'addView', 'addInstance', 'addRect',
    'addText', 'packColor', 'textWidth', 'encodeFrame', 'cube', 'plane', 'sphere', 'cylinder',
  ]
  for (const name of names) assert.equal(typeof gfx[name], 'function', name)
  assert.deepEqual(gfx.FLAG, { BLOOM: 1, SCANLINES: 2, VIGNETTE: 4, FXAA: 8 })
  assert.deepEqual(gfx.KIND, { LIT: 0, UNLIT: 1, GRID: 2 })
  assert.deepEqual(gfx.STYLE, {
    PLAIN: 0, ASPHALT: 1, CONCRETE: 2, BRICK: 3, METAL: 4,
    DIRT: 5, WINDOWS: 6, HAZARD: 7, RIBBED: 8,
  })
})

test('available probes op_gfx_available and degrades to false', () => {
  globalThis.core = undefined
  assert.equal(gfx.available(), false)
  const calls = install({ op_gfx_available: () => true })
  assert.equal(gfx.available(), true)
  assert.deepEqual(calls.at(-1), ['op_gfx_available'])
  install({ op_gfx_available: () => false })
  assert.equal(gfx.available(), false)
  install({ op_gfx_available: () => { throw new Error('unknown op') } })
  assert.equal(gfx.available(), false)
})

test('native calls fail loudly without core.op', () => {
  globalThis.core = undefined
  assert.throws(() => gfx.close(1), /core\.op is unavailable/)
  assert.throws(() => gfx.quit(), /core\.op is unavailable/)
  assert.throws(() => gfx.pollInput(1), /core\.op is unavailable/)
})

test('window lifecycle ops send the frozen names and argument shapes', () => {
  const calls = install({ op_gfx_open: () => 7 })
  assert.equal(gfx.open({ title: 'Neon', width: 640, height: 480 }), 7)
  assert.equal(calls.at(-1)[0], 'op_gfx_open')
  assert.deepEqual(JSON.parse(calls.at(-1)[1]), {
    title: 'Neon', width: 640, height: 480, fullscreen: false, vsync: true, resizable: true,
  })
  gfx.open()
  assert.deepEqual(JSON.parse(calls.at(-1)[1]), {
    title: 'jsrex', width: 1024, height: 768, fullscreen: false, vsync: true, resizable: true,
  })
  gfx.setFullscreen(7, true)
  gfx.setFullscreen(7, 0)
  gfx.close(7)
  gfx.quit()
  assert.deepEqual(calls.slice(-4), [
    ['op_gfx_set_fullscreen', 7, true],
    ['op_gfx_set_fullscreen', 7, false],
    ['op_gfx_close', 7],
    ['op_gfx_quit'],
  ])
})

test('createMesh packs the mesh upload layout with little-endian floats and indices', () => {
  const calls = install({ op_gfx_mesh_create: () => 3 })
  const vertices = new Float32Array([0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1])
  const indices = new Uint32Array([0, 1, 0])
  assert.equal(gfx.createMesh(7, vertices, indices), 3)
  assert.deepEqual(calls.at(-1).slice(0, 2), ['op_gfx_mesh_create', 7])
  const bytes = calls.at(-1)[2]
  assert.equal(bytes instanceof Uint8Array, true)
  assert.equal(bytes.byteLength, 8 + 16 * 4 + 3 * 4)
  assert.equal(u32(bytes, 0), 2)
  assert.equal(u32(bytes, 4), 3)
  assert.deepEqual(f32s(bytes, 8, 16), Array.from(vertices))
  const index_offset = 8 + 16 * 4
  assert.deepEqual([0, 1, 2].map((i) => u32(bytes, index_offset + i * 4)), [0, 1, 0])
})

test('createMesh accepts plain arrays and null indices', () => {
  const calls = install({ op_gfx_mesh_create: () => 1 })
  const vertices = [0, 0, 0, 0, 1, 0, 0, 0]
  gfx.createMesh(7, vertices, null)
  const bytes = calls.at(-1)[2]
  assert.equal(bytes.byteLength, 8 + 8 * 4)
  assert.equal(u32(bytes, 0), 1)
  assert.equal(u32(bytes, 4), 0)
  assert.deepEqual(f32s(bytes, 8, 8), vertices)
  assert.throws(() => gfx.createMesh(7, [0, 1, 2], null), /8 floats per vertex/)
})

test('destroyMesh routes op_gfx_mesh_destroy', () => {
  const calls = install()
  gfx.destroyMesh(7, 5)
  assert.deepEqual(calls.at(-1), ['op_gfx_mesh_destroy', 7, 5])
})

test('submit copies bytes and routes op_gfx_submit', () => {
  const calls = install()
  const frame = gfx.encodeFrame(gfx.createFrame())
  gfx.submit(7, frame)
  assert.equal(calls.at(-1)[0], 'op_gfx_submit')
  assert.equal(calls.at(-1)[1], 7)
  const sent = calls.at(-1)[2]
  assert.equal(sent instanceof Uint8Array, true)
  assert.deepEqual(Array.from(sent), Array.from(frame))
  assert.equal(sent === frame, false, 'submit sends a copy')
})

test('pollInput and info parse JSON results', () => {
  const snapshot = {
    closed: false,
    width: 1280,
    height: 720,
    fps: 59.8,
    keys: ['KeyW'],
    pressed: [],
    mouse: { x: 1, y: 2, down: [] },
    pads: [],
  }
  const diagnostics = { adapter: 'lavapipe', backend: 'vulkan', width: 1280, height: 720 }
  const calls = install({
    op_gfx_input: () => JSON.stringify(snapshot),
    op_gfx_info: () => JSON.stringify(diagnostics),
  })
  assert.deepEqual(gfx.pollInput(7), snapshot)
  assert.deepEqual(gfx.info(7), diagnostics)
  assert.deepEqual(calls, [
    ['op_gfx_input', 7],
    ['op_gfx_info', 7],
  ])
})

test('createFrame carries the documented defaults', () => {
  const frame = gfx.createFrame()
  assert.deepEqual(frame.clear, [0.01, 0.012, 0.03, 1])
  assert.deepEqual(frame.fog, [0.02, 0.01, 0.05, 0.006])
  assert.deepEqual(frame.sun, [0.3, 0.8, 0.2, 1])
  assert.deepEqual(frame.ambient, [0.25, 0.25, 0.35, 0.4])
  assert.equal(frame.time, 0)
  assert.equal(frame.flags, gfx.FLAG.BLOOM | gfx.FLAG.FXAA)
  assert.deepEqual(frame.views, [])
  assert.deepEqual(frame.instances, [])
  assert.deepEqual(frame.overlays, [])
  assert.equal(frame.text, '')
})

test('packColor packs RGBA bytes and textWidth follows the glyph-cell formula', () => {
  assert.equal(gfx.packColor(255, 0, 0, 255), 0xff0000ff)
  assert.equal(gfx.packColor(1, 2, 3, 4), 0x04030201)
  assert.equal(gfx.packColor(10, 20, 30), 0xff1e140a)
  assert.equal(gfx.textWidth('ABC', 0.05, 16 / 9), (3 * 0.05 * 0.75) / (16 / 9))
  assert.equal(gfx.textWidth('', 0.05, 16 / 9), 0)
})

test('addView applies defaults and addInstance normalizes fields', () => {
  const frame = gfx.createFrame()
  assert.equal(gfx.addView(frame, { rect: [0, 0, 1, 1], eye: [1, 2, 3], target: [0, 0, 0] }), frame)
  assert.deepEqual(frame.views[0], {
    rect: [0, 0, 1, 1], eye: [1, 2, 3], target: [0, 0, 0], up: [0, 1, 0], fov: 0.95, near: 0.1, far: 500,
  })
  const model = new Float32Array(16)
  model[12] = 4
  assert.equal(gfx.addInstance(frame, { mesh: 2, model, tint: [0.5, 0.25, 0.125, 1] }), frame)
  assert.equal(frame.instances[0].mesh, 2)
  assert.equal(frame.instances[0].viewMask, 0)
  assert.equal(frame.instances[0].emissive, 0)
  assert.equal(frame.instances[0].kind, gfx.KIND.LIT)
  assert.equal(frame.instances[0].style, 0)
  assert.equal(frame.instances[0].model[12], 4)
  gfx.addInstance(frame, { mesh: 2, model, style: gfx.STYLE.BRICK })
  assert.equal(frame.instances[1].style, gfx.STYLE.BRICK)
  gfx.addInstance(frame, { mesh: 2, model, style: Number.NaN })
  assert.equal(frame.instances[2].style, 0)
  gfx.addInstance(frame, { mesh: 2, model, style: Infinity })
  assert.equal(frame.instances[3].style, 0)
  assert.throws(() => gfx.addInstance(frame, { mesh: 1, model: [1, 2], tint: [1, 1, 1] }), /16 floats/)
})

test('addRect and addText pack colors and UTF-8 text ranges', () => {
  const frame = gfx.createFrame()
  gfx.addRect(frame, { x: 0.1, y: 0.2, w: 0.3, h: 0.4, color: [1, 0, 0.5, 1] })
  gfx.addText(frame, { text: 'ABé', x: 0.5, y: 0.25, size: 0.04, color: gfx.packColor(255, 128, 0, 255) })
  assert.equal(frame.text, 'ABé')
  assert.equal(frame.overlays.length, 2)
  assert.equal(frame.overlays[0].kind, 0)
  assert.equal(frame.overlays[0].color, gfx.packColor(255, 0, 128, 255))
  assert.equal(frame.overlays[1].kind, 1)
  assert.equal(frame.overlays[1].textOffset, 0)
  assert.equal(frame.overlays[1].textLen, 4)
  assert.equal(frame.overlays[1].w, 0.04)
  assert.equal(frame.overlays[1].h, 0)
  gfx.addText(frame, { text: 'Z', x: 0, y: 0, size: 0.02, color: [1, 1, 1, 1] })
  assert.equal(frame.overlays[2].textOffset, 4)
  assert.equal(frame.overlays[2].textLen, 1)
})

test('encodeFrame writes the NGF1 header, view, instance, overlays and text blob', () => {
  const frame = gfx.createFrame({
    clear: [0.5, 0.25, 0.125, 1],
    fog: [0.125, 0.25, 0.5, 0.0625],
    sun: [0, 0.5, 0, 0.75],
    ambient: [0.25, 0.5, 0.75, 0.25],
    time: 1.5,
    flags: gfx.FLAG.BLOOM | gfx.FLAG.VIGNETTE,
  })
  const view = {
    rect: [0, 0, 0.5, 1],
    eye: [1, 2, 3],
    target: [4, 5, 6],
    up: [0, 1, 0],
    fov: 0.5,
    near: 0.25,
    far: 100,
  }
  gfx.addView(frame, view)
  const model = new Float32Array(16)
  model[0] = 2
  model[12] = 7
  model[13] = 8
  model[14] = 9
  gfx.addInstance(frame, {
    mesh: 3,
    model,
    tint: [0.5, 0.25, 0.75, 1],
    emissive: 0.5,
    kind: gfx.KIND.GRID,
    viewMask: 1,
    style: gfx.STYLE.BRICK,
  })
  gfx.addRect(frame, { x: 0.125, y: 0.25, w: 0.5, h: 0.0625, color: [1, 0, 0, 1] })
  gfx.addText(frame, { text: 'go', x: 0.5, y: 0.75, size: 0.0625, color: gfx.packColor(0, 255, 0, 255) })
  const bytes = gfx.encodeFrame(frame)
  const instance_base = 112 + 80
  const overlay_base = instance_base + 104
  const text_base = overlay_base + 64
  assert.equal(bytes.byteLength, text_base + 2)
  assert.deepEqual(Array.from(bytes.subarray(0, 4)), [0x4e, 0x47, 0x46, 0x31])
  assert.equal(u32(bytes, 0), 0x3146474e)
  assert.equal(u32(bytes, 4), 1)
  assert.equal(u32(bytes, 8), 1)
  assert.equal(u32(bytes, 12), 1)
  assert.equal(u32(bytes, 16), 2)
  assert.equal(u32(bytes, 20), gfx.FLAG.BLOOM | gfx.FLAG.VIGNETTE)
  assert.equal(u32(bytes, 24), 2)
  assert.equal(u32(bytes, 28), 0)
  assert.deepEqual(f32s(bytes, 32, 4), [0.5, 0.25, 0.125, 1])
  assert.deepEqual(f32s(bytes, 48, 4), [0.125, 0.25, 0.5, 0.0625])
  assert.deepEqual(f32s(bytes, 64, 4), [0, 0.5, 0, 0.75])
  assert.deepEqual(f32s(bytes, 80, 4), [0.25, 0.5, 0.75, 0.25])
  assert.equal(f32(bytes, 96), 1.5)
  assert.deepEqual(f32s(bytes, 100, 3), [0, 0, 0])
  assert.deepEqual(f32s(bytes, 112, 4), [0, 0, 0.5, 1])
  assert.deepEqual(f32s(bytes, 128, 4), [1, 2, 3, 0])
  assert.deepEqual(f32s(bytes, 144, 4), [4, 5, 6, 0])
  assert.deepEqual(f32s(bytes, 160, 4), [0, 1, 0, 0])
  assert.deepEqual(f32s(bytes, 176, 4), [0.5, 0.25, 100, 0])
  assert.equal(u32(bytes, instance_base), 3)
  assert.equal(u32(bytes, instance_base + 4), 1)
  assert.deepEqual(f32s(bytes, instance_base + 8, 4), [0.5, 0.25, 0.75, 1])
  assert.equal(f32(bytes, instance_base + 24), 2)
  assert.equal(f32(bytes, instance_base + 24 + 12 * 4), 7)
  assert.equal(f32(bytes, instance_base + 24 + 13 * 4), 8)
  assert.equal(f32(bytes, instance_base + 24 + 14 * 4), 9)
  assert.deepEqual(f32s(bytes, instance_base + 88, 4), [0.5, 2, 3, 0])
  assert.equal(f32(bytes, instance_base + 96), 3)
  assert.equal(u32(bytes, overlay_base), 0)
  assert.equal(u32(bytes, overlay_base + 4), gfx.packColor(255, 0, 0, 255))
  assert.deepEqual(f32s(bytes, overlay_base + 8, 4), [0.125, 0.25, 0.5, 0.0625])
  assert.equal(u32(bytes, overlay_base + 24), 0)
  assert.equal(u32(bytes, overlay_base + 28), 0)
  const text_overlay = overlay_base + 32
  assert.equal(u32(bytes, text_overlay), 1)
  assert.equal(u32(bytes, text_overlay + 4), gfx.packColor(0, 255, 0, 255))
  assert.deepEqual(f32s(bytes, text_overlay + 8, 4), [0.5, 0.75, 0.0625, 0])
  assert.equal(u32(bytes, text_overlay + 24), text_base)
  assert.equal(u32(bytes, text_overlay + 28), 2)
  assert.equal(new TextDecoder().decode(bytes.subarray(text_base)), 'go')
  assert.equal(text_base % 4, 0)
  assert.deepEqual(Array.from(gfx.encodeFrame(frame)), Array.from(bytes))
})

test('encodeFrame offsets UTF-8 text by byte length', () => {
  const frame = gfx.createFrame()
  gfx.addText(frame, { text: 'é', x: 0, y: 0, size: 0.05, color: [1, 1, 1, 1] })
  gfx.addText(frame, { text: 'x', x: 0, y: 0, size: 0.05, color: [1, 1, 1, 1] })
  const bytes = gfx.encodeFrame(frame)
  const overlay_base = 112
  const text_base = overlay_base + 64
  assert.equal(u32(bytes, overlay_base + 24), text_base)
  assert.equal(u32(bytes, overlay_base + 28), 2)
  assert.equal(u32(bytes, overlay_base + 32 + 24), text_base + 2)
  assert.equal(u32(bytes, overlay_base + 32 + 28), 1)
  assert.equal(new TextDecoder().decode(bytes.subarray(text_base)), 'éx')
})

const check_mesh = (mesh, vertex_count, index_count) => {
  assert.equal(mesh.vertices instanceof Float32Array, true)
  assert.equal(mesh.indices instanceof Uint32Array, true)
  assert.equal(mesh.vertices.length, vertex_count * 8)
  assert.equal(mesh.indices.length, index_count)
  for (let i = 0; i < mesh.vertices.length; i++) assert.ok(Number.isFinite(mesh.vertices[i]))
  for (let i = 0; i < mesh.vertices.length; i += 8) {
    const norm = Math.hypot(mesh.vertices[i + 3], mesh.vertices[i + 4], mesh.vertices[i + 5])
    assert.ok(Math.abs(norm - 1) < 1e-5, 'unit normal')
  }
  for (const index of mesh.indices) assert.ok(index < vertex_count, 'index in bounds')
}

test('cube, plane, sphere and cylinder build indexed unit primitives', () => {
  const cube = gfx.cube()
  check_mesh(cube, 24, 36)
  for (let i = 0; i < cube.vertices.length; i += 8) {
    for (const axis of [0, 1, 2]) assert.ok(Math.abs(cube.vertices[i + axis]) <= 0.5 + 1e-6)
  }
  const plane = gfx.plane()
  check_mesh(plane, 4, 6)
  for (let i = 0; i < plane.vertices.length; i += 8) {
    assert.equal(plane.vertices[i + 1], 0)
    assert.deepEqual([plane.vertices[i + 3], plane.vertices[i + 4], plane.vertices[i + 5]], [0, 1, 0])
    assert.ok(Math.abs(plane.vertices[i]) <= 0.5 + 1e-6)
    assert.ok(Math.abs(plane.vertices[i + 2]) <= 0.5 + 1e-6)
  }
  const sphere = gfx.sphere()
  check_mesh(sphere, 9 * 13, 8 * 12 * 6)
  for (let i = 0; i < sphere.vertices.length; i += 8) {
    const radius = Math.hypot(sphere.vertices[i], sphere.vertices[i + 1], sphere.vertices[i + 2])
    assert.ok(Math.abs(radius - 0.5) < 1e-5, 'sphere radius 0.5')
  }
  check_mesh(gfx.sphere(6, 4), 5 * 7, 4 * 6 * 6)
  const cylinder = gfx.cylinder()
  check_mesh(cylinder, 4 * 12 + 6, 12 * 6 + 2 * 12 * 3)
  for (let i = 0; i < cylinder.vertices.length; i += 8) {
    assert.ok(Math.abs(cylinder.vertices[i + 1]) <= 0.5 + 1e-6)
    assert.ok(Math.hypot(cylinder.vertices[i], cylinder.vertices[i + 2]) <= 0.5 + 1e-6)
  }
  check_mesh(gfx.cylinder(6), 4 * 6 + 6, 6 * 6 + 2 * 6 * 3)
})

globalThis.core = undefined
