// core/index — the opcode → handler table for the core protocol.

import { WINDOW_HANDLERS } from './windows.js'
import { ATOM_HANDLERS } from './atoms.js'
import { SELECTION_HANDLERS } from './selection.js'
import { DRAW_HANDLERS } from './draw.js'
import { DRAW_PATH_HANDLERS } from './draw_paths.js'
import { DRAW_TEXT_HANDLERS } from './draw_text.js'
import { INPUT_HANDLERS } from './input.js'
import { FONT_HANDLERS } from './fonts.js'
import { KEYBOARD_HANDLERS } from './keyboard.js'
import { COLORMAP_HANDLERS } from './colormap.js'
import { CURSOR_HANDLERS } from './cursor.js'
import { HOSTS_HANDLERS } from './hosts.js'
import { MISC_HANDLERS } from './misc.js'

export const CORE_HANDLERS = Object.freeze({
  ...WINDOW_HANDLERS,
  ...ATOM_HANDLERS,
  ...SELECTION_HANDLERS,
  ...DRAW_HANDLERS,
  ...DRAW_PATH_HANDLERS,
  ...DRAW_TEXT_HANDLERS,
  ...INPUT_HANDLERS,
  ...FONT_HANDLERS,
  ...KEYBOARD_HANDLERS,
  ...COLORMAP_HANDLERS,
  ...CURSOR_HANDLERS,
  ...HOSTS_HANDLERS,
  ...MISC_HANDLERS,
})
