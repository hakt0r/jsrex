// rt:ui scene — the widget tree to the frozen native protocol and to HTML.

const KINDS = new Set(['column', 'row', 'label', 'button', 'spacer', 'divider'])

let next_button_id = 1

const bad_node = (node) => {
  throw new TypeError(`rt:ui: scene node must be an object, got ${typeof node}`)
}

const bad_kind = (kind) => {
  throw new TypeError(`rt:ui: unknown scene node kind ${JSON.stringify(kind)}`)
}

const data_only = (props) => {
  const out = {}
  for (const [key, value] of Object.entries(props)) {
    if (typeof value !== 'function' && value !== undefined) out[key] = value
  }
  return out
}

const convert = (node, handlers) => {
  if (!node || typeof node !== 'object') return bad_node(node)
  if (!KINDS.has(node.kind)) return bad_kind(node.kind)
  const { onClick, children, ...rest } = node
  const out = data_only(rest)
  if (children) out.children = children.map((child) => convert(child, handlers))
  if (typeof onClick === 'function') {
    out.id = next_button_id++
    handlers.set(out.id, onClick)
  }
  return out
}

export function toNative(tree) {
  const handlers = new Map()
  return { scene: convert(tree, handlers), handlers }
}

const escape_text = (value) =>
  String(value).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const escape_attr = (value) => escape_text(value).replace(/"/g, '&quot;')

const px = (value) => (typeof value === 'number' ? `${value}px` : value)

const ALIGN = Object.freeze({
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  stretch: 'stretch',
})

const JUSTIFY = Object.freeze({
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  between: 'space-between',
})

const border_rule = (value) =>
  typeof value === 'number' ? `${value}px solid currentColor` : `1px solid ${value}`

const text_rules = (node) => {
  const rules = []
  if (node.color !== undefined) rules.push(`color:${node.color}`)
  if (node.size !== undefined) rules.push(`font-size:${px(node.size)}`)
  if (node.bold) rules.push('font-weight:bold')
  return rules
}

const style_rules = (node, kind) => {
  const rules = []
  if (kind === 'column' || kind === 'row') rules.push('display:flex', `flex-direction:${kind}`)
  if (node.gap !== undefined) rules.push(`gap:${px(node.gap)}`)
  if (node.padding !== undefined) rules.push(`padding:${px(node.padding)}`)
  if (node.background !== undefined) rules.push(`background:${node.background}`)
  if (node.border !== undefined) rules.push(`border:${border_rule(node.border)}`)
  if (node.radius !== undefined) rules.push(`border-radius:${px(node.radius)}`)
  if (node.width !== undefined) rules.push(`width:${px(node.width)}`)
  if (node.height !== undefined) rules.push(`height:${px(node.height)}`)
  if (node.grow !== undefined) rules.push(`flex-grow:${node.grow}`)
  if (node.align !== undefined) rules.push(`align-items:${ALIGN[node.align] ?? node.align}`)
  if (node.justify !== undefined) {
    rules.push(`justify-content:${JUSTIFY[node.justify] ?? node.justify}`)
  }
  if (kind === 'label' || kind === 'button') rules.push(...text_rules(node))
  if (kind === 'label' && node.wrap !== undefined) {
    rules.push(`white-space:${node.wrap ? 'pre-wrap' : 'nowrap'}`)
  }
  return rules
}

const style_attr = (node, kind) => {
  const rules = style_rules(node, kind)
  return rules.length ? ` style="${escape_attr(rules.join(';'))}"` : ''
}

const children_html = (node, next_id) =>
  (node.children ?? []).map((child) => node_html(child, next_id)).join('')

const button_html = (node, next_id) => {
  const id = node.id ?? next_id()
  return `<button data-jsrex-id="${id}"${style_attr(node, 'button')}>${escape_text(node.label ?? '')}</button>`
}

const divider_html = (node) => {
  const color = node.color ?? node.background ?? '#d0d0d0'
  const height = node.height ?? 1
  return `<div${style_attr({ ...node, background: color, height }, 'divider')}></div>`
}

const node_html = (node, next_id) => {
  if (!node || typeof node !== 'object') return bad_node(node)
  switch (node.kind) {
    case 'column':
    case 'row':
      return `<div${style_attr(node, node.kind)}>${children_html(node, next_id)}</div>`
    case 'label':
      return `<span${style_attr(node, 'label')}>${escape_text(node.text ?? '')}</span>`
    case 'button':
      return button_html(node, next_id)
    case 'spacer':
      return '<div style="flex:1"></div>'
    case 'divider':
      return divider_html(node)
    default:
      return bad_kind(node.kind)
  }
}

const counter = () => {
  let id = 0
  return () => ++id
}

const BRIDGE_SCRIPT = `<script>
document.addEventListener('click', (event) => {
  const target = event.target.closest('[data-jsrex-id]')
  if (!target) return
  const bridge = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.jsrex
  if (!bridge) return
  bridge.postMessage(JSON.stringify({ type: 'click', id: Number(target.dataset.jsrexId) }))
})
</script>`

const PAGE_STYLE =
  'html,body{margin:0;min-height:100%;font-family:system-ui,sans-serif;background:#fff;color:#1f2328}'

const page = (markup) =>
  `<!doctype html><html><head><meta charset="utf-8"><style>${PAGE_STYLE}</style></head><body>${markup}${BRIDGE_SCRIPT}</body></html>`

export const toHtml = (tree, options = {}) => {
  const markup = node_html(tree, counter())
  return options.bridge ? page(markup) : markup
}

export const toWindowOptions = (options = {}) => ({
  title: options.title ?? 'jsrex',
  width: options.width ?? 1024,
  height: options.height ?? 768,
  ...(options.background ? { background: options.background } : {}),
})
