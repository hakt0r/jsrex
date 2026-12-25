import { KEYSYM } from 'rt:x11/server/keymap.js'

export const keysym_utf8 = (keysym) => {
  if (keysym >= 0x20 && keysym <= 0x7e) return String.fromCharCode(keysym)
  if (keysym >= 0xa0 && keysym <= 0xff) return String.fromCodePoint(keysym)
  if (keysym >= 0x0100 && keysym < 0xfd00) return String.fromCodePoint(keysym)
  if (keysym >= 0x01000100 && keysym <= 0x0110ffff) return String.fromCodePoint(keysym - 0x01000000)
  return ''
}

const dead_table = (rows) => Object.fromEntries(rows.map(([dead, pairs]) => [
  KEYSYM[dead],
  Object.fromEntries(pairs),
]))

const DEAD_TABLE = dead_table([
  ['dead_acute', [['a', 'á'], ['e', 'é'], ['i', 'í'], ['o', 'ó'], ['u', 'ú'], ['y', 'ý'], ['c', 'ć'], ['n', 'ń'], ['s', 'ś'], ['z', 'ź'], ['A', 'Á'], ['E', 'É'], ['I', 'Í'], ['O', 'Ó'], ['U', 'Ú'], ['Y', 'Ý'], ['C', 'Ć'], ['N', 'Ń'], ['S', 'Ś'], ['Z', 'Ź']]],
  ['dead_grave', [['a', 'à'], ['e', 'è'], ['i', 'ì'], ['o', 'ò'], ['u', 'ù'], ['A', 'À'], ['E', 'È'], ['I', 'Ì'], ['O', 'Ò'], ['U', 'Ù']]],
  ['dead_circumflex', [['a', 'â'], ['e', 'ê'], ['i', 'î'], ['o', 'ô'], ['u', 'û'], ['A', 'Â'], ['E', 'Ê'], ['I', 'Î'], ['O', 'Ô'], ['U', 'Û']]],
  ['dead_diaeresis', [['a', 'ä'], ['e', 'ë'], ['i', 'ï'], ['o', 'ö'], ['u', 'ü'], ['y', 'ÿ'], ['A', 'Ä'], ['E', 'Ë'], ['I', 'Ï'], ['O', 'Ö'], ['U', 'Ü'], ['Y', 'Ÿ']]],
  ['dead_tilde', [['a', 'ã'], ['n', 'ñ'], ['o', 'õ'], ['A', 'Ã'], ['N', 'Ñ'], ['O', 'Õ']]],
  ['dead_cedilla', [['c', 'ç'], ['s', 'ş'], ['C', 'Ç'], ['S', 'Ş']]],
  ['dead_caron', [['c', 'č'], ['d', 'ď'], ['e', 'ě'], ['n', 'ň'], ['r', 'ř'], ['s', 'š'], ['t', 'ť'], ['z', 'ž'], ['C', 'Č'], ['D', 'Ď'], ['E', 'Ě'], ['N', 'Ň'], ['R', 'Ř'], ['S', 'Š'], ['T', 'Ť'], ['Z', 'Ž']]],
  ['dead_abovering', [['a', 'å'], ['u', 'ů'], ['A', 'Å'], ['U', 'Ů']]],
  ['dead_macron', [['a', 'ā'], ['e', 'ē'], ['i', 'ī'], ['o', 'ō'], ['u', 'ū'], ['A', 'Ā'], ['E', 'Ē'], ['I', 'Ī'], ['O', 'Ō'], ['U', 'Ū']]],
  ['dead_breve', [['a', 'ă'], ['g', 'ğ'], ['A', 'Ă'], ['G', 'Ğ']]],
  ['dead_doubleacute', [['o', 'ő'], ['u', 'ű'], ['O', 'Ő'], ['U', 'Ű']]],
  ['dead_ogonek', [['a', 'ą'], ['e', 'ę'], ['A', 'Ą'], ['E', 'Ę']]],
  ['dead_abovedot', [['e', 'ė'], ['z', 'ż'], ['E', 'Ė'], ['Z', 'Ż']]],
])

const DEAD_SPACE = Object.freeze({
  [KEYSYM.dead_acute]: '´',
  [KEYSYM.dead_grave]: '`',
  [KEYSYM.dead_circumflex]: '^',
  [KEYSYM.dead_diaeresis]: '¨',
  [KEYSYM.dead_tilde]: '~',
  [KEYSYM.dead_cedilla]: '¸',
  [KEYSYM.dead_caron]: 'ˇ',
  [KEYSYM.dead_abovering]: '°',
  [KEYSYM.dead_macron]: '¯',
  [KEYSYM.dead_breve]: '˘',
  [KEYSYM.dead_doubleacute]: '˝',
  [KEYSYM.dead_ogonek]: '˛',
})

export const create_composer = () => {
  let pending = 0
  return {
    get pending() {
      return pending
    },
    reset() {
      pending = 0
      return null
    },
    feed(keysym) {
      if (pending !== 0) {
        const dead = pending
        pending = 0
        if (keysym === 0x20) return DEAD_SPACE[dead] ?? ''
        const base = keysym_utf8(keysym)
        const composed = DEAD_TABLE[dead]?.[base]
        return composed ?? base
      }
      if (DEAD_TABLE[keysym] !== undefined) {
        pending = keysym
        return null
      }
      return keysym_utf8(keysym)
    },
  }
}
