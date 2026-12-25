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

export const selection_matches = (key, { deviceid, sourceid, master } = {}) => {
  if (key === 0) return true
  if (key === 1) return master === true
  if (deviceid !== undefined && key === deviceid) return true
  return sourceid !== undefined && key === sourceid
}

export const mask_has = (words, bit) => (((words?.[bit >> 5] ?? 0) >>> (bit & 31)) & 1) !== 0

export const mask_bits = (words) => {
  const bits = []
  if (words === null || words === undefined) return bits
  for (let word = 0; word < words.length; word++) {
    const value = words[word] >>> 0
    if (value === 0) continue
    for (let offset = 0; offset < 32; offset++) if ((value & (1 << offset)) !== 0) bits.push(word * 32 + offset)
  }
  return bits
}

export const has_event = (masks, bit, device = {}) => {
  for (const [key, words] of masks) {
    if (!selection_matches(key, device)) continue
    if (mask_has(words, bit)) return true
  }
  return false
}
