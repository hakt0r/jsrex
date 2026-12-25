// rt:x11/server — the reusable X11 server engine.
//
// The engine owns per-client framing, setup success/failure, request length and
// BIG-REQUESTS limits, the output queue, opcode routing, the resource/state
// layer and every core-protocol handler. A consumer supplies its screen shape,
// auth policy, extension modules and a `hooks` record that reaches the parts
// only the consumer can implement:
//
//   create_state({ width, height, mmWidth, mmHeight, config, hooks })
//     hooks.create_input(screen)            -> state.input
//     hooks.own_selections?(state)          -> consumer-owned selections at boot
//     hooks.drawables { drawable_destroy, drawable_image, mark_painted,
//                       notify_mapped, window_background }
//     hooks.render    { copy, fill, queue_readback, renderer_of,
//                       paint_points, paint_lines, paint_rects, paint_arcs,
//                       paint_poly, paint_text8 }
//     hooks.input     { state_mask, warp, set_focus, keyboard_control,
//                       set_leds, allow_events, pointer_window,
//                       sync_pointer_cursor, sync_pointer_focus }
//     hooks.present   { notify_configure, notify_msc, present,
//                       queue_present, select_input }
//     hooks.cursor    { cursor_from_pixmaps, hide_cursor, set_cursor,
//                       show_cursor }
//     hooks.ext       { randr: { outputs },
//                       glyphs: { ensure_atlas, glyph_rect, release_glyph,
//                                 upload_glyph },
//                       input: { device_by_id, pointer_window, set_focus,
//                                sync_pointer_cursor, sync_pointer_focus,
//                                warp, keyboard_mods, keyboard_state,
//                                set_repeat, motion, button, key },
//                       shm: { load },
//                       dri3: { read_gpu, free_gpu },
//                       vblank: { current_msc, vblank_ust } }
//
// Core handlers call these through `state.hooks`; nothing under server/ imports
// a consumer. Extensions are installed with `install_extensions(state, { modules,
// advertised })`, which fills `state.byMajor` / `state.byName`. The bundled
// modules live in `./server/ext/index.js`.

import { create_connection } from './server/connection.js'

export {
  create_client,
  create_connection,
  ID_MASK,
  keep_remainder,
  release_client_id,
  take_client_id,
  take_output,
} from './server/connection.js'
export { create_dispatch } from './server/dispatch.js'
export { make_ctx } from './server/ctx.js'
export { CORE_HANDLERS } from './server/core/index.js'
export {
  create_state,
  depth_of_visual,
  PIXMAP_FORMATS,
  ROOT_COLORMAP,
  ROOT_VISUAL,
  ROOT_WINDOW,
  screen_setup,
  tick_time,
} from './server/state.js'
export { install_extensions, query_extension } from './server/extensions.js'

export const create_server = ({ dispatch, screen, pixmap_formats, accept_setup, free_client_resources }) => ({
  dispatch,
  ...create_connection({ dispatch, screen, pixmap_formats, accept_setup, free_client_resources }),
})
