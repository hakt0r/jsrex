// rt:ui pack — package an entry module into a self-contained executable.

import { OP, op } from './bridge.js'

/**
 * Package `entry` (a module specifier) into a single, self-contained executable.
 *
 * Resolves to the output path. Native, via `op_ui_pack`; the runtime embeds the
 * entry module and the vendored assets so the shipped binary is self-hosted.
 */
export function pack(entry, options = {}) {
  return op(OP.PACK, entry, options)
}
