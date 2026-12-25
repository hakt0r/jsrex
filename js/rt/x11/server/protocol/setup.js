// setup — the connection handshake in both directions.

import { writer } from './writer.js'

const VENDOR = 'dominux'

export const parse_setup = (bytes) => {
  if (bytes.length < 12) return null
  const order = bytes[0] === 0x42 ? 'B' : 'l'
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const little = order === 'l'
  const major = view.getUint16(2, little)
  const minor = view.getUint16(4, little)
  const nameLength = view.getUint16(6, little)
  const dataLength = view.getUint16(8, little)
  const nameStart = 12
  const dataStart = nameStart + nameLength + ((4 - (nameLength & 3)) & 3)
  const end = dataStart + dataLength
  if (end > bytes.length) return null
  return {
    order,
    little,
    major,
    minor,
    authName: new TextDecoder().decode(bytes.subarray(nameStart, nameStart + nameLength)),
    authData: bytes.subarray(dataStart, end),
    consumed: end,
  }
}

export const setup_failure = (reason) => {
  const w = writer({ little: true })
  const text = new TextEncoder().encode(reason).subarray(0, 255)
  w.u8(0).u8(text.length)
  w.u16(11).u16(0)
  const length_at = w.length
  w.u16(0)
  w.bytes(text)
  while (w.length < 32) w.pad(1)
  w.patch_u16(length_at, w.length / 4 - 2)
  return w.finish()
}

const vendor_padded = (w) => {
  const vendor = new TextEncoder().encode(VENDOR)
  w.bytes(vendor)
  const pad = (4 - (vendor.length & 3)) & 3
  for (let i = 0; i < pad; i++) w.u8(0)
}

const pixmap_format = (w, format) => {
  w.u8(format.depth).u8(format.bitsPerPixel).u8(format.scanlinePad).pad(5)
}

const visual = (w, v) => {
  w.u32(v.id).u8(v.class).u8(v.bitsPerPixel).u16(v.colormapEntries)
  w.u32(v.redMask).u32(v.greenMask).u32(v.blueMask).pad(4)
}

const depth = (w, d) => {
  w.u8(d.depth).pad(1).u16(d.visuals.length).pad(4)
  for (const v of d.visuals) visual(w, v)
}

const screen = (w, s) => {
  w.u32(s.root).u32(s.defaultColormap).u32(s.whitePixel).u32(s.blackPixel)
  w.u32(s.currentInputMasks)
  w.u16(s.width).u16(s.height).u16(s.mmWidth).u16(s.mmHeight)
  w.u16(s.minInstalledMaps).u16(s.maxInstalledMaps)
  w.u32(s.rootVisual)
  w.u8(s.backingStores).u8(s.saveUnders).u8(s.rootDepth).u8(s.depths.length)
  for (const d of s.depths) depth(w, d)
}

/**
 * Build the SetupSuccess packet. `info` is the server's screen description:
 *
 *   { little, release, idBase, idMask, maxRequestLength, imageByteOrder,
 *     bitmapBitOrder, minKeycode, maxKeycode, pixmapFormats, screens }
 */
export const setup_success = (info) => {
  const little = info.little ?? true
  const w = writer({ little })
  w.u8(1).u8(0).u16(11).u16(0)
  const length_at = w.length
  w.u16(0)
  w.u32(info.release ?? 12101000)
  w.u32(info.idBase ?? 0)
  w.u32(info.idMask ?? 0x1fffff)
  w.u32(info.motionBufferSize ?? 256)
  w.u16(VENDOR.length)
  w.u16(info.maxRequestLength ?? 65535)
  w.u8(info.screens.length).u8(info.pixmapFormats.length)
  w.u8(info.imageByteOrder ?? 0)
  w.u8(info.bitmapBitOrder ?? 0)
  w.u8(info.scanlineUnit ?? 32)
  w.u8(info.scanlinePad ?? 32)
  w.u8(info.minKeycode ?? 8)
  w.u8(info.maxKeycode ?? 255)
  w.pad(4)
  vendor_padded(w)
  for (const format of info.pixmapFormats) pixmap_format(w, format)
  for (const s of info.screens) screen(w, s)
  w.patch_u16(length_at, w.length / 4 - 2)
  return w.finish()
}
