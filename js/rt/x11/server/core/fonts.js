// core/fonts — built-in XLFD bitmap fonts and the text-extent requests.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { add_resource, client_owns, free_resource } from '../resources.js'
import { read_string } from './helpers.js'

export const CHAR_WIDTH = 8
export const FONT_ASCENT = 11
export const FONT_DESCENT = 3

const FIRST_CHAR = 0
const LAST_CHAR = 255
const CHAR_COUNT = LAST_CHAR - FIRST_CHAR + 1

const FAMILIES = [
  { aliases: ['fixed', '6x13'], family: 'fixed', pixels: 13, points: 120, average: 80 },
  { aliases: ['9x15'], family: 'fixed', pixels: 15, points: 140, average: 90 },
  { aliases: ['cursor'], family: 'cursor', pixels: 16, points: 160, average: 80 },
]

const CHARSETS = [
  { registry: 'ISO8859', encoding: '1' },
  { registry: 'ISO8859', encoding: '2' },
  { registry: 'ISO8859', encoding: '3' },
  { registry: 'ISO8859', encoding: '4' },
  { registry: 'ISO8859', encoding: '5' },
  { registry: 'KOI8', encoding: 'R' },
  { registry: 'ISO8859', encoding: '7' },
  { registry: 'ISO8859', encoding: '9' },
  { registry: 'ISO8859', encoding: '13' },
  { registry: 'ISO8859', encoding: '14' },
  { registry: 'ISO8859', encoding: '15' },
  { registry: 'JISX0208.1983', encoding: '0' },
  { registry: 'KSC5601.1987', encoding: '0' },
  { registry: 'GB2312.1980', encoding: '0' },
  { registry: 'JISX0201.1976', encoding: '0' },
  { registry: 'ISO10646', encoding: '1' },
]

const font_of = (name, family, charset, fullName = name) => ({
  name,
  fullName,
  family: family.family,
  pixels: family.pixels,
  points: family.points,
  average: family.average,
  registry: charset.registry,
  encoding: charset.encoding,
})

const xlfd = (family, charset) => {
  const head = `-misc-${family.family}-medium-r-normal--${family.pixels}-${family.points}`
  const tail = `${charset.registry.toLowerCase()}-${charset.encoding.toLowerCase()}`
  return `${head}-75-75-c-${family.average}-${tail}`
}

const build_fonts = () => {
  const fonts = []
  for (const family of FAMILIES) {
    const canonical = xlfd(family, CHARSETS[0])
    for (const alias of family.aliases) fonts.push(font_of(alias, family, CHARSETS[0], canonical))
    for (const charset of CHARSETS) fonts.push(font_of(xlfd(family, charset), family, charset))
  }
  return fonts
}

const FONTS = build_fonts()
const FONT_BY_NAME = new Map(FONTS.map((font) => [font.name.toLowerCase(), font]))
const DEFAULT_FONT = FONT_BY_NAME.get('fixed')

const matches = (pattern, name) => {
  if (pattern === '' || pattern === '*') return true
  const escaped = pattern.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')
  return new RegExp(`^${escaped}$`, 'i').test(name)
}

const resolve_font = (name) =>
  FONT_BY_NAME.get(name.toLowerCase()) ?? FONTS.find((font) => matches(name, font.name)) ?? DEFAULT_FONT

const font_record = (state, id) => state.resources.get(id)?.font ?? DEFAULT_FONT

const open_font = (ctx) => {
  const { state, client } = ctx
  const r = ctx.req.r
  const fid = r.u32()
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  if (!client_owns(client, fid) || state.resources.has(fid)) return ctx.error(ERROR.IDChoice, fid)
  add_resource(state, client, fid, { type: 'font', name, font: resolve_font(name) })
  return null
}

const close_font = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'font') === null) return ctx.error(ERROR.Font, id)
  free_resource(ctx.state, id)
  return null
}

const write_char_info = (w, leftBearing, rightBearing, width, ascent, descent) =>
  w.i16(leftBearing).i16(rightBearing).i16(width).i16(ascent).i16(descent).u16(0)

const write_bounds = (w) => write_char_info(w, 0, CHAR_WIDTH - 1, CHAR_WIDTH, FONT_ASCENT, FONT_DESCENT)

const font_properties = (ctx, font) => {
  const atom = (name) => ctx.atom(name)
  return [
    [atom('FONTNAME_REGISTRY'), atom('Misc')],
    [atom('FOUNDRY'), atom('Misc')],
    [atom('FAMILY_NAME'), atom(font.family)],
    [atom('WEIGHT_NAME'), atom('Medium')],
    [atom('SLANT'), atom('R')],
    [atom('SETWIDTH_NAME'), atom('Normal')],
    [atom('PIXEL_SIZE'), font.pixels],
    [atom('POINT_SIZE'), font.points],
    [atom('RESOLUTION_X'), 75],
    [atom('RESOLUTION_Y'), 75],
    [atom('SPACING'), atom('C')],
    [atom('AVERAGE_WIDTH'), font.average],
    [atom('CHARSET_REGISTRY'), atom(font.registry)],
    [atom('CHARSET_ENCODING'), atom(font.encoding)],
    [atom('FONT'), atom(font.fullName)],
  ]
}

const fontable = (ctx, id) => {
  if (ctx.res(id, 'font') !== null) return font_record(ctx.state, id)
  const gc = ctx.res(id, 'gc')
  return gc === null ? null : font_record(ctx.state, gc.values.font)
}

const query_font = (ctx) => {
  const id = ctx.req.r.u32()
  const font = fontable(ctx, id)
  if (font === null) return ctx.error(ERROR.Font, id)
  const properties = font_properties(ctx, font)
  return ctx.reply(0, (w) => {
    write_bounds(w).pad(4)
    write_bounds(w).pad(4)
    w.u16(FIRST_CHAR).u16(LAST_CHAR).u16(FIRST_CHAR).u16(properties.length)
    w.u8(0).u8(0).u8(0).u8(0)
    w.i16(FONT_ASCENT).i16(FONT_DESCENT)
    w.u32(CHAR_COUNT)
    for (const [name, value] of properties) w.u32(name).u32(value)
    for (let index = 0; index < CHAR_COUNT; index++) write_bounds(w)
  })
}

const query_text_extents = (ctx) => {
  const { req } = ctx
  const r = req.r
  const fid = r.u32()
  if (fontable(ctx, fid) === null) return ctx.error(ERROR.Font, fid)
  const chars = Math.max(0, (r.remaining >> 1) - (req.data !== 0 ? 1 : 0))
  const width = chars * CHAR_WIDTH
  return ctx.reply(0, (w) => {
    w.i16(FONT_ASCENT).i16(FONT_DESCENT).i16(FONT_ASCENT).i16(FONT_DESCENT)
    w.i32(width).i32(0).i32(width).pad(4)
  })
}

const list_fonts = (ctx) => {
  const r = ctx.req.r
  const maxNames = r.u16()
  const length = r.u16()
  const pattern = read_string(r, length)
  const names = FONTS.filter((font) => matches(pattern, font.name)).slice(0, maxNames).map((font) => font.name)
  return ctx.reply(0, (w) => {
    w.u16(names.length).pad(22)
    for (const name of names) w.u8(name.length).string8(name)
  })
}

const list_info_reply = (ctx, font, hint) => {
  const properties = font_properties(ctx, font)
  return ctx.reply(font.name.length, (w) => {
    write_bounds(w).pad(4)
    write_bounds(w).pad(4)
    w.u16(FIRST_CHAR).u16(LAST_CHAR).u16(FIRST_CHAR).u16(properties.length)
    w.u8(0).u8(0).u8(0).u8(0)
    w.i16(FONT_ASCENT).i16(FONT_DESCENT)
    w.u32(hint)
    for (const [name, value] of properties) w.u32(name).u32(value)
    w.string8(font.name)
    w.align()
  })
}

const list_fonts_with_info = (ctx) => {
  const r = ctx.req.r
  const maxNames = r.u16()
  const length = r.u16()
  const pattern = read_string(r, length)
  const fonts = FONTS.filter((font) => matches(pattern, font.name)).slice(0, maxNames)
  fonts.forEach((font, index) => ctx.client.out.push(list_info_reply(ctx, font, fonts.length - index - 1)))
  ctx.client.out.push(ctx.empty())
  return null
}

const set_font_path = (ctx) => {
  const r = ctx.req.r
  const count = r.u16()
  r.pad(2)
  const paths = []
  for (let i = 0; i < count; i++) paths.push(read_string(r, r.u8()))
  ctx.state.fontPath = paths
  return null
}

const get_font_path = (ctx) =>
  ctx.reply(0, (w) => {
    const paths = ctx.state.fontPath ?? []
    w.u16(paths.length).pad(22)
    for (const path of paths) w.u8(path.length).string8(path)
  })

export const FONT_HANDLERS = {
  [CORE.OpenFont]: open_font,
  [CORE.CloseFont]: close_font,
  [CORE.QueryFont]: query_font,
  [CORE.QueryTextExtents]: query_text_extents,
  [CORE.ListFonts]: list_fonts,
  [CORE.ListFontsWithInfo]: list_fonts_with_info,
  [CORE.SetFontPath]: set_font_path,
  [CORE.GetFontPath]: get_font_path,
}
