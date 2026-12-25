// XFIXES cursor image replies — the active sprite as premultiplied ARGB.

const argb_pixel = (pixels, offset) => {
  const b = pixels[offset] ?? 0
  const g = pixels[offset + 1] ?? 0
  const r = pixels[offset + 2] ?? 0
  const a = pixels[offset + 3] ?? 0
  const scale = (value) => Math.floor((a * value) / 255)
  return ((a << 24) | (scale(r) << 16) | (scale(g) << 8) | scale(b)) >>> 0
}

const cursor_serial = (state) => {
  const cursor = state.cursor ?? null
  const pixels = state.cursorPixels ?? null
  if (cursor === null && pixels === null) return 0
  const mark = state.cursorSerialMark
  if (mark !== undefined && mark.cursor === cursor && mark.pixels === pixels) return state.cursorSerial ?? 0
  state.cursorSerial = (state.cursorSerial ?? 0) + 1
  state.cursorSerialMark = { cursor, pixels }
  return state.cursorSerial
}

const cursor_image = (state) => {
  const cursor = state.cursor ?? {}
  const pointer = state.input?.pointer ?? {}
  return {
    x: Math.round(pointer.x ?? 0),
    y: Math.round(pointer.y ?? 0),
    width: cursor.width ?? 0,
    height: cursor.height ?? 0,
    xhot: cursor.hotspotX ?? state.cursorHot?.x ?? 0,
    yhot: cursor.hotspotY ?? state.cursorHot?.y ?? 0,
    serial: cursor_serial(state),
    pixels: state.cursorPixels ?? null,
  }
}

const write_cursor_header = (w, info) =>
  w.i16(info.x).i16(info.y).u16(info.width).u16(info.height).u16(info.xhot).u16(info.yhot).u32(info.serial)

const write_cursor_image = (w, info) => {
  const count = info.width * info.height
  for (let index = 0; index < count; index++) {
    w.u32(info.pixels === null ? 0 : argb_pixel(info.pixels, index * 4))
  }
  return w
}

export const get_cursor_image = (ctx) => {
  const info = cursor_image(ctx.state)
  return ctx.reply(0, (w) => {
    write_cursor_header(w, info).pad(8)
    write_cursor_image(w, info)
  })
}

export const get_cursor_image_name = (ctx, name) => {
  const info = cursor_image(ctx.state)
  return ctx.reply(0, (w) => {
    write_cursor_header(w, info).u32(ctx.atom(name)).u16(name.length).pad(2)
    write_cursor_image(w, info)
    w.string8(name).align()
  })
}
