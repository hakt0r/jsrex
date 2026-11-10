// rt:ui widgets — plain-data constructors shared by every backend.

export const STYLE_KEYS = Object.freeze([
  'gap',
  'padding',
  'background',
  'border',
  'radius',
  'width',
  'height',
  'grow',
  'align',
  'justify',
])

const LABEL_KEYS = Object.freeze(['text', 'size', 'color', 'bold', 'wrap'])
const BUTTON_KEYS = Object.freeze([
  'label',
  'onClick',
  'size',
  'color',
  'background',
  'padding',
  'radius',
  'bold',
])

const present = (child) => child !== null && child !== undefined && child !== false

export const flattenChildren = (children) => children.flat(Infinity).filter(present)

export const pick = (props = {}, keys = STYLE_KEYS) => {
  const out = {}
  for (const key of keys) if (props[key] !== undefined) out[key] = props[key]
  return out
}

const defined = (props) => {
  const out = {}
  for (const [key, value] of Object.entries(props)) if (value !== undefined) out[key] = value
  return out
}

const container = (kind, props, children) => ({
  kind,
  ...pick(props),
  children: flattenChildren(children),
})

export const Column = (props, ...children) => container('column', props, children)

export const Row = (props, ...children) => container('row', props, children)

export const Label = (props = {}) => ({ kind: 'label', ...pick(props, LABEL_KEYS) })

export const Button = (props = {}) => ({ kind: 'button', ...pick(props, BUTTON_KEYS) })

export const Spacer = () => ({ kind: 'spacer' })

export const Divider = (props = {}) => ({ kind: 'divider', ...defined(props) })
