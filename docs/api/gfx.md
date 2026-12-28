# `rt:gfx` — native windows and 3D rendering

`rt:gfx` is the JS surface over the `rt-gfx` native module: one window with a
wgpu 3D renderer, a 2D overlay pass, keyboard/mouse/gamepad input, and a pure-JS
NGF1 frame encoder plus mesh primitives. It is desktop-only and needs the
`rt:gfx` module installed; feature-detect with `available()`.

```js
import {
  available, open, close, quit, setFullscreen,
  createMesh, destroyMesh, submit, pollInput,
  createFrame, addView, addInstance, addRect, addText, encodeFrame,
  cube, KIND, FLAG, STYLE,
} from 'rt:gfx'

if (available()) {
  const win = open({ title: 'Neon Micro', width: 1280, height: 720, vsync: true })
  const mesh = createMesh(win, cube().vertices, cube().indices)
  const frame = createFrame({ flags: FLAG.BLOOM | FLAG.FXAA })
  addView(frame, { rect: [0, 0, 1, 1], eye: [0, 3, 8], target: [0, 0, 0] })
  const model = new Float32Array(16)
  model[12] = 0
  model[13] = 1
  model[14] = 0
  addInstance(frame, { mesh, model, tint: [0.2, 0.9, 1, 1], emissive: 0.5 })
  addText(frame, { text: 'READY', x: 0.02, y: 0.04, size: 0.06, color: [1, 1, 1, 1] })
  submit(win, encodeFrame(frame))
  const input = pollInput(win)
  if (input.closed) close(win)
  setFullscreen(win, true)
  quit()
}
```

Every native call goes through `core.op(name, ...args)` with the frozen op names
`op_gfx_available`, `op_gfx_open`, `op_gfx_close`, `op_gfx_quit`,
`op_gfx_set_fullscreen`, `op_gfx_mesh_create`, `op_gfx_mesh_destroy`,
`op_gfx_submit`, `op_gfx_input` and `op_gfx_info`.

## `available()`

Returns `true` when `op_gfx_available` reports a display (`DISPLAY` or
`WAYLAND_DISPLAY` is set). Returns `false` when the runtime bridge is missing or
the `rt:gfx` module is not installed instead of throwing, so it is safe to probe.

## Window lifecycle

### `open(options = {})` → `number`

Opens a native window and returns its numeric window id. `options` is sent as
JSON with these fields and defaults:

| Option | Default | Meaning |
| --- | --- | --- |
| `title` | `'jsrex'` | Window title |
| `width` | `1024` | Initial framebuffer width in pixels |
| `height` | `768` | Initial framebuffer height in pixels |
| `fullscreen` | `false` | Start borderless fullscreen |
| `vsync` | `true` | Present mode (`Fifo` when true) |
| `resizable` | `true` | Allow window resize |

### `close(id)`

Posts a close for window `id`; the window thread exits and releases its GPU
resources. The native side returns unit.

### `quit()`

Closes every window opened by this process (`op_gfx_quit`).

### `setFullscreen(id, enabled)`

Toggles borderless fullscreen for window `id`. `enabled` is coerced to a boolean
before it crosses the bridge.

## Meshes

### `createMesh(id, vertices, indices?)` → `number`

Uploads a mesh to window `id` and returns a 1-based mesh id. `vertices` is a
`Float32Array` or plain array of **8 floats per vertex** (`pos xyz`, `normal
xyz`, `uv xy`); a length that is not a multiple of 8 throws a `RangeError`.
`indices` is a `Uint32Array`, plain array, or `null`/omitted for a non-indexed
triangle list.

The binary payload is the §4.2 mesh upload, little-endian:

| Offset | Size | Field |
| --- | --- | --- |
| `0` | 4 | `u32 vertex_count` |
| `4` | 4 | `u32 index_count` (`0` = non-indexed) |
| `8` | `vertex_count * 32` | `f32[pos/uv...]` interleaved `pos3 normal3 uv2` |
| `8 + vertex_count * 32` | `index_count * 4` | `u32` triangle-list indices |

### `destroyMesh(id, meshId)`

Releases mesh `meshId` on window `id` (`op_gfx_mesh_destroy`).

## Presenting and input

### `submit(id, bytes)`

Sends the latest NGF1 frame (a `Uint8Array`, usually from `encodeFrame`) to
window `id`. The bytes are copied before crossing the bridge; the native side
stores them in the window's latest-frame mailbox and wakes the window.

### `pollInput(id)` → `object`

Returns the window's input snapshot parsed from the JSON produced by
`op_gfx_input`. Shape:

```js
{
  closed: false,
  width: 1280, height: 720, fps: 59.8,
  keys: ['KeyW', 'Space'],       // currently held
  pressed: ['Enter'],            // edges since the previous poll, then cleared
  mouse: { x: 0, y: 0, down: [] },
  pads: [
    { connected: true, lx: 0, ly: 0, rx: 0, ry: 0, lt: 0, rt: 0, down: ['a'], pressed: ['start'] },
  ],
}
```

`keys` and `pressed` use the key names from `PLAN.md` §3.4 (`KeyW`, `Space`,
`Enter`, `Escape`, `ArrowUp`, …). Mouse coordinates are framebuffer pixels.

### `info(id)` → `object`

Returns renderer diagnostics parsed from `op_gfx_info`, for example
`{ adapter, backend, width, height }`.

## Constants

```js
FLAG = { BLOOM: 1, SCANLINES: 2, VIGNETTE: 4, FXAA: 8 }
KIND = { LIT: 0, UNLIT: 1, GRID: 2 }
STYLE = { PLAIN: 0, ASPHALT: 1, CONCRETE: 2, BRICK: 3, METAL: 4,
          DIRT: 5, WINDOWS: 6, HAZARD: 7, RIBBED: 8 }
```

`FLAG` bits set the frame's post-processing flags. `KIND` selects the instance
shading model: lit, unlit/emissive, or procedural grid floor. `STYLE` selects a
procedural surface texture applied only to `KIND.LIT` instances; `KIND.UNLIT`
and `KIND.GRID` ignore it.

| `STYLE` | Look |
| --- | --- |
| `PLAIN` (0) | No texture; exact base lit shading |
| `ASPHALT` (1) | Noisy aggregate grain, tar seams, worn patches, wet puddle sheen |
| `CONCRETE` (2) | ~2.5 m slab joints, stains, cracks, speckle |
| `BRICK` (3) | Offset ~0.55 × 0.22 m brick rows, mortar, grime, dark bricks |
| `METAL` (4) | ~2 m panel seams, rivets, rust streaks and patches |
| `DIRT` (5) | Multi-octave coarse noise, gravel speckle, worn tracks |
| `WINDOWS` (6) | ~1.8 × 2.4 m facade grid, dark mullions, random lit/flickering windows |
| `HAZARD` (7) | Diagonal tint/dark hazard stripes along the surface tangent |
| `RIBBED` (8) | Corrugated metal ribs along the wall tangent with rust/grime |

## NGF1 frame builder

The frame builder is pure JS and runs without the native module, so frames can
be built and tested anywhere.

### `createFrame(opts = {})`

Creates a frame builder record. Defaults:

| Field | Default | Meaning |
| --- | --- | --- |
| `clear` | `[0.01, 0.012, 0.03, 1]` | Background RGBA (alpha ignored by the renderer) |
| `fog` | `[0.02, 0.01, 0.05, 0.006]` | Fog RGB + density (`exp(-density * dist)`) |
| `sun` | `[0.3, 0.8, 0.2, 1]` | Direction toward the light + intensity |
| `ambient` | `[0.25, 0.25, 0.35, 0.4]` | Ambient RGB + rim light strength |
| `time` | `0` | Seconds, drives grid pulse and animation |
| `flags` | `FLAG.BLOOM \| FLAG.FXAA` | Post-processing flags |
| `views` | `[]` | Camera views (1–4) |
| `instances` | `[]` | Mesh instances (0–8192) |
| `overlays` | `[]` | 2D rect/text overlays (0–1024) |
| `text` | `''` | Concatenated UTF-8 overlay text |

Any header field can be overridden through `opts` (`{ clear, fog, sun,
ambient, time, flags }`). Vectors passed with fewer than four components keep
the remaining defaults.

### `addView(frame, { rect, eye, target, up, fov, near, far })`

Appends a camera view and returns `frame`.

- `rect`: `[x, y, w, h]` fractions of the framebuffer, origin top-left.
- `eye`, `target`: `[x, y, z]` camera position and look-at point.
- `up`: defaults `[0, 1, 0]`.
- `fov`: vertical field of view in radians, default `0.95`.
- `near`: default `0.1`; `far`: default `500`.

### `addInstance(frame, { mesh, model, tint, emissive, kind, style, viewMask })`

Appends a mesh instance and returns `frame`.

- `mesh`: 1-based mesh id from `createMesh`.
- `model`: 16 floats, column-major 4×4 model matrix (`model[12..14]` is the
  translation); anything else throws a `RangeError`.
- `tint`: `[r, g, b, a]`, default `[1, 1, 1, 1]`.
- `emissive`: `0..1`, default `0`.
- `kind`: one of `KIND`, default `KIND.LIT`.
- `style`: one of `STYLE`, default `STYLE.PLAIN` (`0`); non-finite values
  fall back to `0`. Only modulates `KIND.LIT` instances.
- `viewMask`: bit `i` restricts visibility to view `i`; `0` means all views.

### `addRect(frame, { x, y, w, h, color })`

Appends a solid overlay rectangle (fractional coordinates) and returns `frame`.
`color` is either `[r, g, b, a]` with `0..1` floats (alpha defaults to `1`) or
a packed `u32` from `packColor`.

### `addText(frame, { text, x, y, size, color })`

Appends a text overlay and returns `frame`. `size` is the glyph-cell height as a
fraction of framebuffer height (cell width is `0.75 * size`), `x`/`y` are
top-left fractions, and `color` accepts the same forms as `addRect`. The UTF-8
bytes are appended to `frame.text` and recorded as an offset/length pair.

### `packColor(r, g, b, a = 255)` → `number`

Packs four `0..255` byte components into `R | G<<8 | B<<16 | A<<24` as an
unsigned 32-bit integer.

### `textWidth(text, size, aspect)` → `number`

Returns the text width as a fraction of framebuffer width using
`chars * size * 0.75 / aspect`, where `aspect = width / height`. Spaces count
as characters.

### `encodeFrame(frame)` → `Uint8Array`

Serializes the frame into the NGF1 binary format (little-endian, all sections
4-byte aligned):

| Section | Size | Fields |
| --- | --- | --- |
| Header | 112 bytes | magic `0x3146474E` (`NGF1`), version `1`, view/instance/overlay counts, flags, `text_bytes`, reserved `0`; then `clear`, `fog`, `sun`, `ambient` (each `f32×4`), `time` (`f32`), 3 zero pad floats |
| View × count | 80 bytes each | `rect`, `eye`, `target`, `up` (`f32×4` each), `lens` (`fov_y`, `near`, `far`, `0`) |
| Instance × count | 104 bytes each | `u32 mesh`, `u32 view_mask`, `tint f32×4`, `model f32×16` column-major, params `f32×4` (`emissive`, `kind`, `style`, `0`) |
| Overlay × count | 32 bytes each | `u32 kind` (`0` rect, `1` text), `u32 color`, `x`, `y`, `w`, `h` (`f32`), `u32 text_offset`, `u32 text_len` |
| Text blob | `text_bytes` | concatenated UTF-8 text; overlay offsets are bytes from frame start |

## Mesh generators

Each generator is pure JS and returns `{ vertices: Float32Array, indices:
Uint32Array }` with 8 floats per vertex (`pos3 normal3 uv2`), unit-sized and
centered at the origin.

| Generator | Shape |
| --- | --- |
| `cube()` | 1×1×1 box centered at the origin, 24 vertices / 36 indices |
| `plane()` | 1×1 plane in XZ facing `+Y`, 4 vertices / 6 indices |
| `sphere(segments = 12, rings = 8)` | Sphere of radius `0.5`; vertices `(rings+1)*(segments+1)`, indices `rings*segments*6` |
| `cylinder(segments = 12)` | Cylinder of radius `0.5`, height `1` along Y; side and caps with flat normals |

## Notes

- Native errors (unknown window id, malformed frame, size limits) surface as
  errors from `core.op`; the JS builder and generators validate obvious shape
  errors (`vertices` multiple of 8, matrices of 16 floats) before encoding.
- The renderer limits are 4 views, 8192 instances, 1024 overlays, 64 KiB of
  text, 200k vertices and 600k indices per mesh.
- See [`rt:gpui`](./gpui.md) for the widget-based 2D window backend and
  [`rt:gpu`](./gpu.md) for the WebGPU compute surface.
