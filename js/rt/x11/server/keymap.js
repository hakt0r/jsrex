// keymap — the standard evdev→X mapping (keycode = evdev code + 8), four levels
// per key: base, Shift, AltGr (level three), Shift+AltGr.

export const KEYSYM = Object.freeze({
  NoSymbol: 0,
  Escape: 0xff1b,
  Return: 0xff0d,
  Tab: 0xff09,
  BackSpace: 0xff08,
  space: 0x20,
  Shift_L: 0xffe1,
  Shift_R: 0xffe2,
  Control_L: 0xffe3,
  Control_R: 0xffe4,
  Alt_L: 0xffe9,
  Alt_R: 0xffea,
  Super_L: 0xffeb,
  Super_R: 0xffec,
  Meta_L: 0xffe7,
  Meta_R: 0xffe8,
  Menu: 0xff67,
  Caps_Lock: 0xffe5,
  Num_Lock: 0xff7f,
  Scroll_Lock: 0xff14,
  Linefeed: 0xff0a,
  Delete: 0xffff,
  Insert: 0xff63,
  Home: 0xff50,
  End: 0xff57,
  Prior: 0xff55,
  Next: 0xff56,
  Left: 0xff51,
  Up: 0xff52,
  Right: 0xff53,
  Down: 0xff54,
  Begin: 0xff58,
  F1: 0xffbe, F2: 0xffbf, F3: 0xffc0, F4: 0xffc1,
  F5: 0xffc2, F6: 0xffc3, F7: 0xffc4, F8: 0xffc5,
  F9: 0xffc6, F10: 0xffc7, F11: 0xffc8, F12: 0xffc9,
  F13: 0xffca, F24: 0xffd5,
  KP_Enter: 0xff8d,
  KP_Multiply: 0xffaa,
  KP_Add: 0xffab,
  KP_Separator: 0xffac,
  KP_Subtract: 0xffad,
  KP_Decimal: 0xffae,
  KP_Divide: 0xffaf,
  KP_0: 0xffb0, KP_1: 0xffb1, KP_2: 0xffb2, KP_3: 0xffb3, KP_4: 0xffb4,
  KP_5: 0xffb5, KP_6: 0xffb6, KP_7: 0xffb7, KP_8: 0xffb8, KP_9: 0xffb9,
  KP_Equal: 0xffbd,
  KP_Home: 0xff95, KP_Left: 0xff96, KP_Up: 0xff97, KP_Right: 0xff98,
  KP_Down: 0xff99, KP_Prior: 0xff9a, KP_Next: 0xff9b, KP_End: 0xff9c,
  KP_Begin: 0xff9d, KP_Insert: 0xff9e, KP_Delete: 0xff9f,
  Print: 0xff61,
  Pause: 0xff13,
  ISO_Level3_Shift: 0xfe03,
  ISO_Level3_Latch: 0xfe04,
  ISO_Level3_Lock: 0xfe05,
  ISO_Level5_Shift: 0xfe11,
  ISO_Level5_Latch: 0xfe12,
  ISO_Level5_Lock: 0xfe13,
  ISO_Group_Latch: 0xfe06,
  ISO_Next_Group: 0xfe08,
  ISO_Prev_Group: 0xfe0a,
  ISO_First_Group: 0xfe0c,
  ISO_Last_Group: 0xfe0e,
  Mode_switch: 0xff7e,
  dead_grave: 0xfe50,
  dead_acute: 0xfe51,
  dead_circumflex: 0xfe52,
  dead_tilde: 0xfe53,
  dead_macron: 0xfe54,
  dead_breve: 0xfe55,
  dead_abovedot: 0xfe56,
  dead_diaeresis: 0xfe57,
  dead_abovering: 0xfe58,
  dead_doubleacute: 0xfe59,
  dead_caron: 0xfe5a,
  dead_cedilla: 0xfe5b,
  dead_ogonek: 0xfe5c,
  dead_belowdot: 0xfe61,
  dead_doublegrave: 0xfe5f,
  dead_invertedbreve: 0xfe5e,
  XF86AudioMute: 0x1008ff12,
  XF86AudioLowerVolume: 0x1008ff11,
  XF86AudioRaiseVolume: 0x1008ff13,
  XF86AudioPlay: 0x1008ff14,
  XF86AudioStop: 0x1008ff15,
  XF86AudioPrev: 0x1008ff16,
  XF86AudioNext: 0x1008ff17,
  XF86AudioPause: 0x1008ff31,
  XF86Eject: 0x1008ff2c,
  XF86PowerOff: 0x1008ff2a,
  XF86Sleep: 0x1008ff2f,
  XF86WakeUp: 0x1008ff2b,
  XF86HomePage: 0x1008ff18,
  XF86Mail: 0x1008ff19,
  XF86Search: 0x1008ff1b,
  XF86WWW: 0x1008ff2e,
  XF86Back: 0x1008ff26,
  XF86Forward: 0x1008ff27,
  XF86Refresh: 0x1008ff29,
  XF86MonBrightnessDown: 0x1008ff03,
  XF86MonBrightnessUp: 0x1008ff02,
  XF86Display: 0x1008ff59,
  XF86Calculator: 0x1008ff1d,
})

export const KEYSYM_PER_KEYCODE = 4
export const keysyms_per_keycode = 4

export const KEYCODE_MIN = 8
export const KEYCODE_MAX = 255

const EVDEV_TO_X_OFFSET = 8

export const evdev_to_xkeycode = (code) => code + EVDEV_TO_X_OFFSET
export const xkeycode_to_evdev = (keycode) => keycode - EVDEV_TO_X_OFFSET

export const KEY_TYPES = Object.freeze([
  Object.freeze({ name: 'ONE_LEVEL', mask: 0x00, mods: 0x00, levels: 1 }),
  Object.freeze({ name: 'TWO_LEVEL', mask: 0x01, mods: 0x01, levels: 2 }),
  Object.freeze({ name: 'ALPHABETIC', mask: 0x03, mods: 0x01, levels: 2 }),
  Object.freeze({ name: 'KEYPAD', mask: 0x11, mods: 0x01, levels: 2 }),
  Object.freeze({ name: 'FOUR_LEVEL', mask: 0x81, mods: 0x01, levels: 4 }),
])

export const KEY_TYPE_INDEX = Object.freeze(
  Object.fromEntries(KEY_TYPES.map((type, index) => [type.name, index])),
)

export const MODIFIER_NAMES = Object.freeze([
  'shift', 'lock', 'control', 'mod1', 'mod2', 'mod3', 'mod4', 'mod5',
])

export const MODIFIER_KEYCODES = Object.freeze({
  shift: Uint8Array.from([50, 62]),
  lock: Uint8Array.from([66]),
  control: Uint8Array.from([37, 105]),
  mod1: Uint8Array.from([64]),
  mod2: Uint8Array.from([77]),
  mod3: Uint8Array.from([78]),
  mod4: Uint8Array.from([133, 134]),
  mod5: Uint8Array.from([108]),
})

export const MODIFIER_BITS = Object.freeze({
  shift: 0x01, lock: 0x02, control: 0x04, mod1: 0x08,
  mod2: 0x10, mod3: 0x20, mod4: 0x40, mod5: 0x80,
})

export const MODIFIER_MASKS = Object.freeze(
  Object.fromEntries(Object.entries(MODIFIER_KEYCODES).map(([name]) => [name, MODIFIER_BITS[name]])),
)

const KEYPAD = new Set([63, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 104, 106])

const char = (code) => code.charCodeAt(0)
const lower = (code) => code >= 0x61 && code <= 0x7a
const upper = (code) => code >= 0x41 && code <= 0x5a

const table = new Map()

const put = (code, ...syms) => {
  table.set(code, [syms[0] ?? 0, syms[1] ?? 0, syms[2] ?? 0, syms[3] ?? 0])
}

const put_pair = (code, base, shifted) => put(code, char(base), char(shifted))

const DIGITS = ['1234567890', '!@#$%^&*()']
for (let i = 0; i < DIGITS[0].length; i++) put_pair(10 + i, DIGITS[0][i], DIGITS[1][i])

const QWERTY = ['qwertyuiop', '[]', 'asdfghjkl;\'', 'zxcvbnm,./']
const QWERTY_SHIFT = ['QWERTYUIOP', '{}', 'ASDFGHJKL:"', 'ZXCVBNM<>?']
for (let row = 0; row < QWERTY.length; row++) {
  const start = [24, 34, 38, 52][row]
  for (let i = 0; i < QWERTY[row].length; i++) put_pair(start + i, QWERTY[row][i], QWERTY_SHIFT[row][i])
}

put(20, char('-'), char('_'), char('−'), char('—'))
put(21, char('='), char('+'), char('≠'), char('±'))
put(49, char('`'), char('~'), 0x00b0, 0x00d7)
put(51, char('\\'), char('|'), 0x00ac, 0x00a6)
put(59, char(','), char('<'), 0x2026, 0x00b7)
put(60, char('.'), char('>'), 0x00f7, 0x00d7)
put(34, char('['), char('{'), 0x00ab, 0x201c)
put(35, char(']'), char('}'), 0x00bb, 0x201d)
put(94, char('<'), char('>'), char('|'), 0x00a6)

put(9, KEYSYM.Escape)
put(22, KEYSYM.BackSpace)
put(23, KEYSYM.Tab)
put(36, KEYSYM.Return)
put(37, KEYSYM.Control_L)
put(50, KEYSYM.Shift_L)
put(62, KEYSYM.Shift_R)
put(64, KEYSYM.Alt_L)
put(65, KEYSYM.space)
put(66, KEYSYM.Caps_Lock)
put(77, KEYSYM.Num_Lock)
put(78, KEYSYM.Scroll_Lock)
put(105, KEYSYM.Control_R)
put(108, KEYSYM.ISO_Level3_Shift)
put(109, KEYSYM.Linefeed)
put(107, KEYSYM.Print)
put(127, KEYSYM.Pause)
put(133, KEYSYM.Super_L)
put(134, KEYSYM.Super_R)
put(135, KEYSYM.Menu)

for (let i = 0; i < 10; i++) put(67 + i, KEYSYM.F1 + i)
for (let i = 0; i < 12; i++) put(191 + i, KEYSYM.F13 + i)
put(95, KEYSYM.F1 + 10)
put(96, KEYSYM.F1 + 11)

const KEYPAD_KEYS = [
  [79, KEYSYM.KP_7, KEYSYM.KP_Home], [80, KEYSYM.KP_8, KEYSYM.KP_Up],
  [81, KEYSYM.KP_9, KEYSYM.KP_Prior], [83, KEYSYM.KP_4, KEYSYM.KP_Left],
  [84, KEYSYM.KP_5, KEYSYM.KP_Begin], [85, KEYSYM.KP_6, KEYSYM.KP_Right],
  [87, KEYSYM.KP_1, KEYSYM.KP_End], [88, KEYSYM.KP_2, KEYSYM.KP_Down],
  [89, KEYSYM.KP_3, KEYSYM.KP_Next], [90, KEYSYM.KP_0, KEYSYM.KP_Insert],
  [91, KEYSYM.KP_Decimal, KEYSYM.KP_Delete],
]
for (const [code, base, shifted] of KEYPAD_KEYS) put(code, base, shifted)
put(63, KEYSYM.KP_Multiply)
put(82, KEYSYM.KP_Subtract)
put(86, KEYSYM.KP_Add)
put(104, KEYSYM.KP_Enter)
put(106, KEYSYM.KP_Divide)

const NAV = [
  [110, KEYSYM.Home], [111, KEYSYM.Up], [112, KEYSYM.Prior], [113, KEYSYM.Left],
  [114, KEYSYM.Right], [115, KEYSYM.End], [116, KEYSYM.Down], [117, KEYSYM.Next],
  [118, KEYSYM.Insert], [119, KEYSYM.Delete],
]
for (const [code, symbol] of NAV) put(code, symbol)

const MEDIA = [
  [121, KEYSYM.XF86AudioMute], [122, KEYSYM.XF86AudioLowerVolume],
  [123, KEYSYM.XF86AudioRaiseVolume], [124, KEYSYM.XF86PowerOff],
  [158, KEYSYM.XF86WWW], [163, KEYSYM.XF86Mail], [166, KEYSYM.XF86Back],
  [167, KEYSYM.XF86Forward], [169, KEYSYM.XF86Eject], [171, KEYSYM.XF86AudioNext],
  [172, KEYSYM.XF86AudioPlay], [173, KEYSYM.XF86AudioPrev], [174, KEYSYM.XF86AudioStop],
  [180, KEYSYM.XF86HomePage], [181, KEYSYM.XF86Refresh], [225, KEYSYM.XF86Search],
  [232, KEYSYM.XF86MonBrightnessDown], [233, KEYSYM.XF86MonBrightnessUp],
]
for (const [code, symbol] of MEDIA) put(code, symbol)

const KEYCODE_COUNT = KEYCODE_MAX - KEYCODE_MIN + 1

const EMPTY_SYMBOLS = Object.freeze([0, 0, 0, 0])

for (let code = KEYCODE_MIN; code <= KEYCODE_MAX; code++) if (!table.has(code)) table.set(code, [0, 0, 0, 0])

export const TABLE = table

export const symbols_for = (keycode, overrides) => overrides?.get?.(keycode) ?? table.get(keycode) ?? EMPTY_SYMBOLS

export const keysym_for = (keycode, shiftLevel = 0, overrides) => symbols_for(keycode, overrides)[shiftLevel] ?? 0

export const xkb_type_for = (keycode, overrides) => {
  if (KEYPAD.has(keycode)) return 'KEYPAD'
  const syms = symbols_for(keycode, overrides)
  if (syms[2] !== 0 || syms[3] !== 0) return 'FOUR_LEVEL'
  if (lower(syms[0]) && upper(syms[1])) return 'ALPHABETIC'
  if (syms[1] !== 0 && syms[1] !== syms[0]) return 'TWO_LEVEL'
  return 'ONE_LEVEL'
}

export const key_type_for = (keycode, overrides) => {
  const type = xkb_type_for(keycode, overrides)
  return type === 'KEYPAD' ? 'TWO_LEVEL' : type
}

export const key_type_levels = (keycode, overrides) =>
  KEY_TYPES[KEY_TYPE_INDEX[xkb_type_for(keycode, overrides)]].levels

export const xkb_syms = (keycode, overrides) => {
  const syms = symbols_for(keycode, overrides)
  return syms.slice(0, key_type_levels(keycode, overrides))
}

export const is_modifier = (keycode) =>
  MODIFIER_NAMES.some((name) => MODIFIER_KEYCODES[name].includes(keycode))

export const keycode_range = () => ({ first: KEYCODE_MIN, last: KEYCODE_MAX, count: KEYCODE_COUNT })

// XKB key names are exactly four bytes; unknown keys still need a unique name
// so xkbcomp can emit a keycodes section for the full 8..255 range.
export const key_name = (code) => (code < 100 ? `K${String(code).padStart(3, '0')}` : `I${code}`)

/** Flatten the map into the `keysyms-per-keycode` reply array. */
export const keyboard_mapping = (first, count, per = keysyms_per_keycode, overrides) => {
  const out = new Uint32Array(count * per)
  for (let i = 0; i < count; i++) {
    const syms = symbols_for(first + i, overrides)
    for (let j = 0; j < per; j++) out[i * per + j] = syms[j] ?? 0
  }
  return out
}

export const modifier_map = (source) =>
  Object.fromEntries(MODIFIER_NAMES.map((name) => [name, Uint8Array.from(source?.[name] ?? MODIFIER_KEYCODES[name])]))

export const put_symbols = (overrides, keycode, values) => {
  const symbols = [0, 0, 0, 0]
  for (let level = 0; level < KEYSYM_PER_KEYCODE; level++) symbols[level] = values[level] ?? 0
  overrides.set(keycode, symbols)
  return symbols
}

export const key_type_entries = (type) => {
  const entries = []
  const [shift, lock, mod2, mod5] = [0x01, 0x02, 0x10, 0x80]
  if (type === 'TWO_LEVEL') entries.push([shift, 1, shift])
  if (type === 'ALPHABETIC') entries.push([shift, 1, shift], [lock, 1, lock])
  if (type === 'KEYPAD') entries.push([mod2, 1, mod2])
  if (type === 'FOUR_LEVEL') entries.push([shift, 1, shift], [mod5, 2, mod5], [shift | mod5, 3, shift | mod5])
  return entries
}

export const put_modifier = (source, keycode, realMods) => {
  const map = modifier_map(source)
  for (const name of MODIFIER_NAMES) {
    const codes = Array.from(map[name]).filter((code) => code !== keycode)
    if ((realMods & MODIFIER_BITS[name]) !== 0) codes.push(keycode)
    map[name] = Uint8Array.from(codes.sort((left, right) => left - right))
  }
  return map
}
