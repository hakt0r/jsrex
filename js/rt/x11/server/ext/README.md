# ext module contract

Every file here except `index.js` exports exactly one `extension` record:

```js
export const extension = {
  name: 'XFIXES',                 // must equal the wire name in protocol/extensions.js
  handle(ctx) { ... },            // return Uint8Array | null
}
```

`ctx` comes from `server/ctx.js`:

| member | meaning |
| --- | --- |
| `ctx.state` | the server state (resources, clients, screen, input, hooks) |
| `ctx.client` | the calling client (id, base, mask, little, sequence) |
| `ctx.req` | `{ opcode, data, seq, packet, r }`; `r` is the body reader |
| `ctx.little` | connection byte order |
| `ctx.reply(data, body)` | 32-byte reply; `data` is the second header byte (major version for QueryVersion) |
| `ctx.reply_fd(data, fd, body)` | a reply carrying one descriptor |
| `ctx.empty(data)` | reply with no payload |
| `ctx.error(code, value)` | extension error; fills major/minor from the extension |
| `ctx.bad()` | `BadRequest` with the extension major + minor |
| `ctx.res(id, type)` | typed resource lookup, `null` when the type is wrong |
| `ctx.atom(name, onlyIfExists)` | interning |
| `ctx.atom_name(id)` | name or `null` |

Rules:

- Read every field in protocol order; `r.align()` after strings.
- A QueryVersion reply uses `ctx.reply(version.major, …)` and writes
  `majorVersion` and `minorVersion` as two CARD32s.
- Unknown minor opcodes return `ctx.bad()`. Never throw.
- Handlers never write to a socket directly. Replies and effects go through
  `ctx` and the hooks below.

## Consumer hooks

`server.js` documents the full `state.hooks` record. The extensions here use
these groups:

| hook | supplied by | used for |
| --- | --- | --- |
| `hooks.render.{fill,image,mask,triangles,renderer_of}` | renderer | RENDER compositing |
| `hooks.drawables.{drawable_image,mark_painted}` | compositor | drawable images and paint marks |
| `hooks.present.{select_input,present,notify_msc,queue_present}` | presentation | PRESENT and GLX swap |
| `hooks.cursor.{hide_cursor,show_cursor}` | cursor plane | XFIXES hide/show |
| `hooks.ext.randr.outputs(state)` | KMS/DRM | RandR outputs and modes |
| `hooks.ext.glyphs.{ensure_atlas,glyph_rect,release_glyph,upload_glyph}` | glyph backend | RENDER glyph sets |
| `hooks.ext.input.{device_by_id,pointer_window,set_focus,sync_pointer_cursor,sync_pointer_focus,warp,keyboard_mods,keyboard_state,set_repeat,motion,button,key}` | seat/input | XInput, XKB and XTEST |
| `hooks.ext.shm.load(state)` | native shim | MIT-SHM and DRI3 descriptors |
| `hooks.ext.dri3.{read_gpu,free_gpu}` | GPU backend | dma-bufs that refuse mmap |
| `hooks.ext.vblank.{current_msc,vblank_ust}` | display clock | SYNC system counters |
| `hooks.ext.vidmode.mode(state)` | display mode | XFree86-VidModeExtension mode line |

A missing group degrades to a no-op, so the engine answers the protocol even
with no backend; a real session supplies every group at state creation.
