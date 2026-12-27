// state — the single mutable server record. Everything takes it as arg one.
//
// Consumer policy arrives through `hooks`: the input device model and any
// server-owned selections are the only pieces the core protocol cannot build
// on its own. Every handler-facing hook records lives on `state.hooks`.

import { create_atoms } from './protocol/atoms.js'
import { create_selections } from './selections.js'
import { create_access } from './access.js'
import { apply_view, identity_view } from './view.js'

export const ROOT_WINDOW = 0x100
export const ROOT_VISUAL = 0x21
export const ROOT_COLORMAP = 0x20

export const PIXMAP_FORMATS = Object.freeze([
  { depth: 1, bitsPerPixel: 1, scanlinePad: 32 },
  { depth: 24, bitsPerPixel: 32, scanlinePad: 32 },
  { depth: 32, bitsPerPixel: 32, scanlinePad: 32 },
])

const true_color = (id, bitsPerPixel = 32) => ({
  id,
  class: 4,
  bitsPerPixel,
  colormapEntries: 256,
  redMask: 0x00ff0000,
  greenMask: 0x0000ff00,
  blueMask: 0x000000ff,
})

const static_gray = (id) => ({
  id,
  class: 0,
  bitsPerPixel: 1,
  colormapEntries: 2,
  redMask: 0,
  greenMask: 0,
  blueMask: 0,
})

const screen_description = (width, height, mmWidth, mmHeight) => ({
  root: ROOT_WINDOW,
  defaultColormap: ROOT_COLORMAP,
  whitePixel: 0xffffff,
  blackPixel: 0x000000,
  currentInputMasks: 0,
  width,
  height,
  mmWidth,
  mmHeight,
  minInstalledMaps: 1,
  maxInstalledMaps: 1,
  rootVisual: ROOT_VISUAL,
  backingStores: 0,
  saveUnders: 0,
  rootDepth: 24,
  depths: [
    { depth: 1, visuals: [static_gray(ROOT_VISUAL + 1)] },
    { depth: 24, visuals: [true_color(ROOT_VISUAL)] },
    { depth: 32, visuals: [true_color(ROOT_VISUAL + 2)] },
  ],
})

const root_record = (screen) => ({
  type: 'window',
  id: screen.root,
  owner: 0,
  parent: 0,
  children: [],
  x: 0,
  y: 0,
  width: screen.width,
  height: screen.height,
  borderWidth: 0,
  depth: 24,
  class: 1,
  visual: screen.rootVisual,
  mapped: true,
  attributes: {
    backgroundPixmap: 0,
    backgroundPixel: 0x000000,
    borderPixmap: 0,
    borderPixel: 0,
    bitGravity: 0,
    winGravity: 0,
    backingStore: 0,
    backingPlanes: 0xffffffff,
    backingPixel: 0,
    overrideRedirect: false,
    saveUnder: false,
    eventMasks: new Map(),
    dontPropagate: 0,
    colormap: screen.defaultColormap,
    cursor: 0,
  },
  properties: new Map(),
  redirect: null,
})

const default_colormap = (screen) => ({
  type: 'colormap',
  id: screen.defaultColormap,
  owner: 0,
  screen: screen.root,
  entries: new Map(),
})

export const create_state = ({
  width = 1920,
  height = 1080,
  mmWidth = 508,
  mmHeight = 285,
  config = {},
  hooks = {},
} = {}) => {
  const screen = screen_description(width, height, mmWidth, mmHeight)
  const state = {
    config,
    screen,
    view: identity_view(),
    resources: new Map(),
    clients: [],
    nextClientId: 1,
    nextClientBase: 0x200000,
    time: Date.now(),
    atoms: create_atoms(),
    selections: create_selections(),
    input: hooks.create_input(screen),
    access: create_access(),
    focus: screen.root,
    damage: new Map(),
    presents: [],
    pendingDamage: [],
    frame: 0,
    flushRequested: false,
    backend: null,
    hooks,
    extensions: new Map(),
    lastError: null,
  }
  if (config.magnify === true) apply_view(state, { width, height })
  state.resources.set(screen.root, root_record(screen))
  state.resources.set(screen.defaultColormap, default_colormap(screen))
  hooks.own_selections?.(state)
  return state
}

export const depth_of_visual = (state, visual) => {
  for (const entry of state.screen.depths) {
    if (entry.visuals.some((candidate) => candidate.id === visual)) return entry.depth
  }
  return null
}

export const screen_setup = (state) => ({
  root: state.screen.root,
  defaultColormap: state.screen.defaultColormap,
  whitePixel: state.screen.whitePixel,
  blackPixel: state.screen.blackPixel,
  currentInputMasks: state.screen.currentInputMasks,
  width: state.screen.width,
  height: state.screen.height,
  mmWidth: state.screen.mmWidth,
  mmHeight: state.screen.mmHeight,
  minInstalledMaps: state.screen.minInstalledMaps,
  maxInstalledMaps: state.screen.maxInstalledMaps,
  rootVisual: state.screen.rootVisual,
  backingStores: state.screen.backingStores,
  saveUnders: state.screen.saveUnders,
  rootDepth: state.screen.rootDepth,
  depths: state.screen.depths,
})

export const tick_time = (state) => {
  state.time = Date.now()
  return state.time
}
