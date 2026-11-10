// The HTML serialiser for the headless DOM (`js/rt/web/dom.js`). Parsing is the
// native `op_web_parse_html` tree builder (`dom/parser.js`); this file only
// turns nodes back into markup. `script`/`style` and the other RAWTEXT elements
// keep their content verbatim so it round-trips; everything else is escaped.
const HTML_VOID_ELEMENTS = new Set([
  'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input',
  'link', 'meta', 'param', 'source', 'track', 'wbr',
])

const HTML_RAWTEXT_ELEMENTS = new Set(['script', 'style', 'xmp', 'iframe', 'noembed', 'noframes'])

const escape_text = (text) => String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const escape_attribute = (value) => String(value).replace(/&/g, '&amp;').replace(/"/g, '&quot;')

const dom_serialize_children = (node) => {
  if (HTML_RAWTEXT_ELEMENTS.has(node.localName)) return node._childNodes.map(dom_serialize_raw).join('')
  return node.childNodes.map(dom_serialize_html).join('')
}

const dom_serialize_raw = (node) => (node.nodeType === 3 ? node.data : dom_serialize_html(node))

const serialize_doctype = (node) => {
  const publicId = node.publicId === '' ? '' : ` PUBLIC "${node.publicId}"`
  const systemId = node.systemId === '' ? '' : ` "${node.systemId}"`
  return `<!DOCTYPE ${node.name}${publicId}${systemId}>`
}

const dom_serialize_html = (node) => {
  if (node.nodeType === 3) return escape_text(node.data)
  if (node.nodeType === 8) return `<!--${node.data}-->`
  if (node.nodeType === 10) return serialize_doctype(node)
  if (node.nodeType === 1) return serialize_element(node)
  return dom_serialize_children(node)
}

const dom_content_container = (node) => (node.localName === 'template' && node.content ? node.content : node)

const serialize_element = (element) => {
  const tag = element.localName
  const attributes = element.attributes
    .map((attribute) => ` ${attribute.name}="${escape_attribute(attribute.value)}"`)
    .join('')
  if (HTML_VOID_ELEMENTS.has(tag)) return `<${tag}${attributes}>`
  return `<${tag}${attributes}>${dom_serialize_children(dom_content_container(element))}</${tag}>`
}
