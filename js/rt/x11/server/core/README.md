# core handlers

One file per protocol family. `index.js` merges every `*_HANDLERS` map into
`CORE_HANDLERS`, keyed by the numeric opcode from `../protocol/opcodes.js`.

| file | covers |
| --- | --- |
| `windows.js` | window tree, attributes, mapping, configure, geometry |
| `atoms.js` | atoms and window properties |
| `selection.js` | selection owner, clear/request/notify |
| `draw.js` | pixmaps, GCs, area copy, put/get image |
| `draw_paths.js` | points, lines, segments, rectangles, arcs, fill-poly |
| `draw_text.js` | PolyText8/16, ImageText8/16 |
| `gc.js` | GC value-list parsing (not a handler map) |
| `input.js` | pointer, focus, motion history, keymap query, bell |
| `pointer-focus.js` | pointer crossing plans and core/XI2 focus sync |
| `fonts.js` | font resource, extents, list/font-path |
| `keyboard.js` | keymap, keyboard/pointer control, modifier maps |
| `colormap.js` | colormap resources and color allocation |
| `cursor.js` | cursor creation and recolor |
| `misc.js` | extensions, best-size, screen saver, kill client |
| `helpers.js` | CW parsing and delivery helpers (not a handler map) |

Rules: read every field in wire order from `ctx.req.r`, use `ctx.req.data` for
header flags (mode, delete, exposures, format, direction, revert-to), return an
error packet for bad input, and never throw. Consumer rendering, input and
cursor work is reached through `state.hooks`; nothing here imports a consumer.
