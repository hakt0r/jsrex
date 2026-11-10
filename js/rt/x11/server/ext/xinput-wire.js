// XInputExtension — formatting shared by the request handlers and the event path.

export const fp1616 = (w, value) => w.i32(Math.round(value * 65536))

export const fp3232 = (w, value) => {
  const integral = Math.trunc(value)
  w.i32(integral).u32(Math.round((value - integral) * 0x100000000) >>> 0)
}

export const write_mods = (w, mods) => {
  w.u32(mods.base).u32(mods.latched).u32(mods.locked).u32(mods.effective)
  w.u8(mods.group).u8(0).u8(0).u8(mods.group)
}

export const has_event = (masks, bit) =>
  [...masks.values()].some((words) => words.length > 0 && (words[0] & bit) !== 0)
