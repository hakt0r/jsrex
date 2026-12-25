// GLX 1.4 — contexts, drawables, FBConfigs and swap-to-present.

import { GLX, GLX_FBCONFIG, GLX_STRING } from 'rt:x11/server/protocol/glx.js'
import { add_resource, free_resource } from 'rt:x11/server/resources.js'
import { fbconfig_pairs, visual_configs, visual_pairs, visual_words } from './glx-config.js'

const SERVER_MAJOR = 1
const SERVER_MINOR = 4
const EXTENSIONS =
  'GLX_ARB_create_context GLX_EXT_create_context_es_profile GLX_EXT_create_context_es2_profile ' +
  'GLX_EXT_texture_from_pixmap GLX_MESA_query_renderer'
const PBUFFER_DEPTH = 24
const PBUFFER_WIDTH = 0x8041
const PBUFFER_HEIGHT = 0x8040
const NO_PRESENT = Object.freeze({ queue_present: () => null })

const present_hooks = (state) => state.hooks.present ?? NO_PRESENT

export const extension = {
  name: 'GLX',
  handle(ctx) {
    const r = ctx.req.r
    switch (ctx.req.data) {
      case GLX.QueryVersion: return query_version(ctx, r)
      case GLX.GetFBConfigs: return get_fbconfigs(ctx, r)
      case GLX.GetVisualConfigs: return get_visual_configs(ctx, r)
      case GLX.CreateContext: return create_context(ctx, r)
      case GLX.CreateNewContext: return create_new_context(ctx, r)
      case GLX.CreateContextAttribsARB: return create_context_attribs(ctx, r)
      case GLX.SetClientInfoARB: return set_client_info(ctx, r)
      case GLX.SetClientInfo2ARB: return set_client_info(ctx, r)
      case GLX.DestroyContext: return destroy_context(ctx, r)
      case GLX.MakeCurrent: return make_current(ctx, r)
      case GLX.MakeContextCurrent: return make_context_current(ctx, r)
      case GLX.CreateWindow: return create_window(ctx, r)
      case GLX.DestroyWindow: return destroy_window(ctx, r)
      case GLX.CreatePbuffer: return create_pbuffer(ctx, r)
      case GLX.DestroyPbuffer: return destroy_pbuffer(ctx, r)
      case GLX.GetDrawableAttributes: return get_drawable_attributes(ctx, r)
      case GLX.ChangeDrawableAttributes: return change_drawable_attributes(ctx, r)
      case GLX.QueryContext: return query_context(ctx, r)
      case GLX.IsDirect: return is_direct(ctx, r)
      case GLX.QueryServerString: return query_server_string(ctx, r)
      case GLX.QueryExtensionsString: return query_extensions_string(ctx, r)
      case GLX.SwapBuffers: return swap_buffers(ctx, r)
      case GLX.SwapInterval: return swap_interval(ctx, r)
      default: return ctx.bad()
    }
  },
}

const glx = (state) => state.glx ?? (state.glx = { contexts: new Map(), drawables: new Map(), windows: new Map(), pbuffers: new Map(), current: 0, swapInterval: 0 })

const query_version = (ctx, r) => {
  r.u32()
  r.u32()
  return ctx.reply(0, (w) => { w.u32(SERVER_MAJOR); w.u32(SERVER_MINOR) })
}

const write_pairs = (w, values) => {
  for (const value of values) w.u32(value)
}

const get_fbconfigs = (ctx, r) => {
  r.u32()
  const screen = ctx.state.screen
  const configs = visual_configs().map((config) => fbconfig_pairs(screen, config))
  return ctx.reply(0, (w) => {
    w.u32(configs.length).u32(configs[0].length / 2).pad(16)
    for (const pairs of configs) write_pairs(w, pairs)
  })
}

const get_visual_configs = (ctx, r) => {
  r.u32()
  const configs = visual_configs()
  const props = visual_pairs()
  // The GLX reply calls this field numProps but every client reads it as the
  // number of words in one visual config: the 18 word prelude plus the pairs.
  const words = visual_words(configs[0]).length + props.length
  return ctx.reply(0, (w) => {
    w.u32(configs.length).u32(words).pad(16)
    for (const config of configs) {
      write_pairs(w, visual_words(config))
      write_pairs(w, props)
    }
  })
}

const create_context = (ctx, r) => {
  const context = r.u32()
  const visual = r.u32()
  const screen = r.u32()
  const share = r.u32()
  r.skip(4)
  glx(ctx.state).contexts.set(context, { id: context, visual, screen, share })
  return null
}

const create_new_context = (ctx, r) => {
  const context = r.u32()
  const fbconfig = r.u32()
  const screen = r.u32()
  const renderType = r.u32()
  const share = r.u32()
  const isDirect = r.u8()
  r.skip(3)
  glx(ctx.state).contexts.set(context, { id: context, fbconfig, screen, renderType, share, isDirect })
  return null
}

const create_context_attribs = (ctx, r) => {
  const context = r.u32()
  const fbconfig = r.u32()
  const screen = r.u32()
  const share = r.u32()
  r.skip(4)
  r.rest()
  glx(ctx.state).contexts.set(context, { id: context, fbconfig, screen, share })
  return null
}

const set_client_info = (_ctx, r) => {
  r.rest()
  return null
}

const destroy_context = (ctx, r) => {
  glx(ctx.state).contexts.delete(r.u32())
  return null
}

const make_current = (ctx, r) => {
  r.u32()
  const context = r.u32()
  r.u32()
  glx(ctx.state).current = context
  return ctx.reply(0, (w) => w.u32(context))
}

const make_context_current = (ctx, r) => {
  r.u32()
  const drawable = r.u32()
  r.u32()
  const context = r.u32()
  const state = glx(ctx.state)
  state.current = context
  state.drawable = drawable
  return ctx.reply(0, (w) => w.u32(context))
}

const read_attribs = (r) => {
  const count = r.u32()
  const attribs = new Map()
  for (let index = 0; index < count; index++) attribs.set(r.u32(), r.u32())
  return attribs
}

const add_gl_drawable = (state, client, id, width, height) =>
  add_resource(state, client, id, { type: 'pixmap', width, height, depth: PBUFFER_DEPTH })

const create_window = (ctx, r) => {
  r.u32()
  const config = r.u32()
  const window = r.u32()
  const glxwindow = r.u32()
  read_attribs(r)
  const target = ctx.state.resources.get(window)
  const width = target?.width ?? ctx.state.screen.width
  const height = target?.height ?? ctx.state.screen.height
  glx(ctx.state).windows.set(glxwindow, { window, config })
  glx(ctx.state).drawables.set(glxwindow, window)
  add_gl_drawable(ctx.state, ctx.client, glxwindow, width, height)
  return null
}

const destroy_window = (ctx, r) => {
  const id = r.u32()
  glx(ctx.state).windows.delete(id)
  glx(ctx.state).drawables.delete(id)
  free_resource(ctx.state, id)
  return null
}

const create_pbuffer = (ctx, r) => {
  r.u32()
  const config = r.u32()
  const pbuffer = r.u32()
  const attribs = read_attribs(r)
  const width = attribs.get(PBUFFER_WIDTH) ?? ctx.state.screen.width
  const height = attribs.get(PBUFFER_HEIGHT) ?? ctx.state.screen.height
  glx(ctx.state).pbuffers.set(pbuffer, { pbuffer, config, width, height })
  glx(ctx.state).drawables.set(pbuffer, pbuffer)
  add_gl_drawable(ctx.state, ctx.client, pbuffer, width, height)
  return null
}

const destroy_pbuffer = (ctx, r) => {
  const id = r.u32()
  glx(ctx.state).pbuffers.delete(id)
  glx(ctx.state).drawables.delete(id)
  free_resource(ctx.state, id)
  return null
}

const get_drawable_attributes = (ctx, r) => {
  const drawable = r.u32()
  const id = glx(ctx.state).drawables.get(drawable) ?? drawable
  const record = ctx.state.resources.get(id)
  return ctx.reply(0, (w) => {
    w.u32(2).pad(20)
    w.u32(GLX_FBCONFIG.Width).u32(record?.width ?? ctx.state.screen.width)
    w.u32(GLX_FBCONFIG.Height).u32(record?.height ?? ctx.state.screen.height)
  })
}

const change_drawable_attributes = (_ctx, r) => {
  r.u32()
  r.u32()
  r.rest()
  return null
}

const query_context = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => { w.u32(0).pad(20) })
}

const is_direct = (ctx, r) => {
  r.u32()
  return ctx.reply(0, (w) => w.u8(1))
}

const server_string = (name) => (name === GLX_STRING.Vendor ? 'dominux' : name === GLX_STRING.Version ? '1.4' : EXTENSIONS)

const string_reply = (ctx, text) =>
  ctx.reply(0, (w) => { w.pad(4).u32(text.length + 1).pad(16); w.string8(text); w.u8(0); w.align() })

const query_server_string = (ctx, r) => {
  r.u32()
  return string_reply(ctx, server_string(r.u32()))
}

const query_extensions_string = (ctx, r) => {
  r.u32()
  return string_reply(ctx, EXTENSIONS)
}

const swap_buffers = (ctx, r) => {
  r.u32()
  const drawable = r.u32()
  const state = ctx.state
  const id = glx(state).drawables.get(drawable) ?? drawable
  const window = state.resources.get(id)
  present_hooks(state).queue_present(state, { window: window?.id ?? drawable, pixmap: 0, serial: 0, client: ctx.client.id })
  return null
}

const swap_interval = (ctx, r) => {
  r.u32()
  glx(ctx.state).swapInterval = r.u32()
  return null
}
