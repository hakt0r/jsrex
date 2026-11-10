// core/colormap — colormap resources and the color allocation requests.

import { CORE, ERROR } from '../protocol/opcodes.js'
import { depth_of_visual } from '../state.js'
import { add_resource, client_owns, free_resource } from '../resources.js'
import { COLOR_NAMES } from '../color-names.js'
import { read_string } from './helpers.js'

const named_color = (name) => {
  const color = COLOR_NAMES.get(name.toLowerCase())
  return color === undefined ? null : [color[0] * 0x101, color[1] * 0x101, color[2] * 0x101]
}

const pixel_of = (red, green, blue) =>
  (((red >> 8) << 16) | ((green >> 8) << 8) | (blue >> 8)) >>> 0

const color_from_pixel = (pixel) => ({
  red: ((pixel >> 16) & 0xff) * 0x101,
  green: ((pixel >> 8) & 0xff) * 0x101,
  blue: (pixel & 0xff) * 0x101,
})

const create_colormap = (ctx) => {
  const { state, client, req } = ctx
  const r = req.r
  const id = r.u32()
  const windowId = r.u32()
  const visual = r.u32()
  if (ctx.res(windowId, 'window') === null) return ctx.error(ERROR.Window, windowId)
  if (!client_owns(client, id) || state.resources.has(id)) return ctx.error(ERROR.IDChoice, id)
  if (depth_of_visual(state, visual) === null) return ctx.error(ERROR.Match, visual)
  add_resource(state, client, id, { type: 'colormap', screen: windowId, visual, entries: new Map() })
  return null
}

const free_colormap = (ctx) => {
  const id = ctx.req.r.u32()
  if (id === ctx.state.screen.defaultColormap) return ctx.error(ERROR.Colormap, id)
  if (ctx.res(id, 'colormap') === null) return ctx.error(ERROR.Colormap, id)
  free_resource(ctx.state, id)
  return null
}

const copy_colormap_and_free = (ctx) => {
  const { state, client } = ctx
  const r = ctx.req.r
  const id = r.u32()
  const src = r.u32()
  if (!client_owns(client, id) || state.resources.has(id)) return ctx.error(ERROR.IDChoice, id)
  const source = ctx.res(src, 'colormap')
  if (source === null) return ctx.error(ERROR.Colormap, src)
  add_resource(state, client, id, { type: 'colormap', screen: source.screen, visual: source.visual, entries: new Map(source.entries) })
  return null
}

const installed = (state) => (state.installedColormaps ??= new Set())

const install_colormap = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'colormap') === null) return ctx.error(ERROR.Colormap, id)
  installed(ctx.state).add(id)
  return null
}

const uninstall_colormap = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'colormap') === null) return ctx.error(ERROR.Colormap, id)
  installed(ctx.state).delete(id)
  return null
}

const list_installed_colormaps = (ctx) => {
  const id = ctx.req.r.u32()
  if (ctx.res(id, 'window') === null) return ctx.error(ERROR.Window, id)
  const maps = [...installed(ctx.state)]
  return ctx.reply(0, (w) => {
    w.u16(maps.length).pad(22)
    for (const map of maps) w.u32(map)
  })
}

const alloc_color = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const red = r.u16()
  const green = r.u16()
  const blue = r.u16()
  r.pad(2)
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  const pixel = pixel_of(red, green, blue)
  map.entries.set(pixel, { red, green, blue })
  return ctx.reply(0, (w) => w.u16(red).u16(green).u16(blue).pad(2).u32(pixel))
}


const alloc_named_color = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  const color = named_color(name)
  if (color === null) return ctx.error(ERROR.Name, id)
  const pixel = pixel_of(...color)
  map.entries.set(pixel, { red: color[0], green: color[1], blue: color[2] })
  return ctx.reply(0, (w) => {
    w.u32(pixel).u16(color[0]).u16(color[1]).u16(color[2])
    w.u16(color[0]).u16(color[1]).u16(color[2])
  })
}

const alloc_color_cells = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const colors = r.u16()
  const planes = r.u16()
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  return ctx.reply(0, (w) => {
    w.u16(colors).u16(planes).pad(20)
    for (let i = 0; i < colors; i++) w.u32(i)
    for (let i = 0; i < planes; i++) w.u32(1 << i)
  })
}

const alloc_color_planes = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const colors = r.u16()
  r.u16()
  r.u16()
  r.u16()
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  return ctx.reply(0, (w) => {
    w.u16(colors).u16(3).pad(20)
    for (let i = 0; i < colors; i++) w.u32(i)
    w.u32(0x00ff0000).u32(0x0000ff00).u32(0x000000ff)
  })
}

const free_colors = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  r.u32()
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  while (r.remaining >= 4) map.entries.delete(r.u32())
  return null
}

const store_colors = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  while (r.remaining >= 12) {
    const pixel = r.u32()
    const red = r.u16()
    const green = r.u16()
    const blue = r.u16()
    r.pad(2)
    map.entries.set(pixel, { red, green, blue })
  }
  return null
}

const store_named_color = (ctx) => {
  const { req } = ctx
  const r = req.r
  const id = r.u32()
  const pixel = r.u32()
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  const color = named_color(name)
  if (color === null) return ctx.error(ERROR.Name, id)
  const flags = req.data
  const current = map.entries.get(pixel) ?? { red: 0, green: 0, blue: 0 }
  map.entries.set(pixel, {
    red: flags & 1 ? color[0] : current.red,
    green: flags & 2 ? color[1] : current.green,
    blue: flags & 4 ? color[2] : current.blue,
  })
  return null
}

const query_colors = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const map = ctx.res(id, 'colormap')
  if (map === null) return ctx.error(ERROR.Colormap, id)
  const pixels = []
  while (r.remaining >= 4) pixels.push(r.u32())
  return ctx.reply(0, (w) => {
    w.u16(pixels.length).pad(22)
    for (const pixel of pixels) {
      const color = map.entries.get(pixel) ?? color_from_pixel(pixel)
      w.u16(color.red).u16(color.green).u16(color.blue).pad(2)
    }
  })
}

const lookup_color = (ctx) => {
  const r = ctx.req.r
  const id = r.u32()
  const length = r.u16()
  r.pad(2)
  const name = read_string(r, length)
  if (ctx.res(id, 'colormap') === null) return ctx.error(ERROR.Colormap, id)
  const color = named_color(name)
  if (color === null) return ctx.error(ERROR.Name, id)
  return ctx.reply(0, (w) => {
    w.u16(color[0]).u16(color[1]).u16(color[2])
    w.u16(color[0]).u16(color[1]).u16(color[2])
  })
}

export const COLORMAP_HANDLERS = {
  [CORE.CreateColormap]: create_colormap,
  [CORE.FreeColormap]: free_colormap,
  [CORE.CopyColormapAndFree]: copy_colormap_and_free,
  [CORE.InstallColormap]: install_colormap,
  [CORE.UninstallColormap]: uninstall_colormap,
  [CORE.ListInstalledColormaps]: list_installed_colormaps,
  [CORE.AllocColor]: alloc_color,
  [CORE.AllocNamedColor]: alloc_named_color,
  [CORE.AllocColorCells]: alloc_color_cells,
  [CORE.AllocColorPlanes]: alloc_color_planes,
  [CORE.FreeColors]: free_colors,
  [CORE.StoreColors]: store_colors,
  [CORE.StoreNamedColor]: store_named_color,
  [CORE.QueryColors]: query_colors,
  [CORE.LookupColor]: lookup_color,
}
