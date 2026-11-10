// Native HTML tree construction for the headless DOM. `op_web_parse_html`
// (crates/rt-core/src/engine/ops/web/html.rs) emits a flat DFS event stream;
// this file rebuilds it with the same node classes `document.createElement`
// returns. Layout and CSSOM are out of scope, as are XML parsers.
const dom_clear_children = (node) => {
  for (const child of node._childNodes) child._parent = null
  node._childNodes = []
}

const dom_call_parser = (html, mode, namespace, name) => {
  const bytes = new TextEncoder().encode(String(html))
  return globalThis.core.op('op_web_parse_html', bytes, mode, namespace, name)
}

const dom_context_namespace = (context) => context.namespaceURI ?? HTML_NS

const dom_context_name = (context) => context.localName ?? 'body'

const dom_build_element = (document, event) => {
  const element = event.ns === HTML_NS
    ? document.createElement(event.name)
    : document.createElementNS(event.ns, event.name)
  for (const [name, value] of event.attrs) element.setAttribute(name, value)
  return element
}

const dom_build_leaf = (document, event) => {
  if (event.t === 'text') return document.createTextNode(event.data)
  if (event.t === 'comment') return document.createComment(event.data)
  if (event.t === 'doctype') return document.createDocumentType(event.name, event.publicId, event.systemId)
  return document.createTextNode('')
}

const dom_build_events = (document, target, events) => {
  const stack = [target]
  for (const event of events) {
    if (event.t === 'open') {
      const element = dom_build_element(document, event)
      stack[stack.length - 1].appendChild(element)
      stack.push(dom_content_container(element))
      continue
    }
    if (event.t === 'close') {
      if (stack.length > 1) stack.pop()
      continue
    }
    stack[stack.length - 1].appendChild(dom_build_leaf(document, event))
  }
}

const dom_parse_fragment = (html, context, target, document) => {
  const namespace = dom_context_namespace(context)
  const name = dom_context_name(context)
  const tree = dom_call_parser(html, 'fragment', namespace, name)
  dom_build_events(document, target, tree.events)
}

const dom_parse_document = (html) => {
  const document = new Document()
  dom_clear_children(document)
  const tree = dom_call_parser(html, 'document', HTML_NS, 'html')
  dom_build_events(document, document, tree.events)
  return document
}

class DOMParser {
  parseFromString(text, type) {
    if (String(type).toLowerCase() === 'text/html') return dom_parse_document(text)
    throw new DOMException(`jsrex DOM: DOMParser does not implement ${type}`, 'SyntaxError')
  }
}

class XMLSerializer {
  serializeToString(node) {
    return dom_serialize_html(node)
  }
}

class DOMImplementation {
  createHTMLDocument(title) {
    const document = new Document()
    if (title === undefined) return document
    const element = document.createElement('title')
    element.textContent = String(title)
    document.head.appendChild(element)
    return document
  }
}
