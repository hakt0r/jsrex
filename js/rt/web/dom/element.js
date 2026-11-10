// The element/document layer of the headless DOM: `Element`, `HTMLElement`,
// `DocumentFragment`, `Document`, `DOMTokenList` and the `dataset` proxy. Extends
// `Node` from `dom/node.js`, so it must be included after that file and before
// `dom.js` (which instantiates the document).
const class_tokens = (element) => element.getAttribute('class')?.split(/\s+/).filter(Boolean) ?? []
const set_class_tokens = (element, tokens) => element.setAttribute('class', tokens.join(' '))

const HTML_NS = 'http://www.w3.org/1999/xhtml'
const ADJACENT_POSITIONS = new Set(['beforebegin', 'afterbegin', 'beforeend', 'afterend'])

const element_for = (namespaceURI, localName) => {
  if (namespaceURI !== HTML_NS) return Element
  return localName.toLowerCase() === 'template' ? HTMLTemplateElement : HTMLElement
}

const set_inner_html = (element, container, html) => {
  dom_clear_children(container)
  dom_parse_fragment(String(html), element, container, owner_document(element))
}

const adjacent_context = (element, position) => {
  if (!ADJACENT_POSITIONS.has(position)) throw new DOMException(`jsrex DOM: invalid adjacent position "${position}"`, 'SyntaxError')
  if (position === 'beforebegin') return element.parentNode === null ? null : { parent: element.parentNode, reference: element }
  if (position === 'afterend') return element.parentNode === null ? null : { parent: element.parentNode, reference: element.nextSibling }
  if (position === 'afterbegin') return { parent: element, reference: element.firstChild }
  return { parent: element, reference: null }
}

const parser_context = (element, position) =>
  position === 'beforebegin' || position === 'afterend' ? element.parentElement ?? element : element

const attribute_key = (element, name) =>
  element._namespaceURI === HTML_NS ? String(name).toLowerCase() : String(name)

class DOMTokenList {
  constructor(element) {
    this._element = element
  }

  get length() {
    return class_tokens(this._element).length
  }

  get value() {
    return this._element.getAttribute('class') ?? ''
  }

  item(index) {
    return class_tokens(this._element)[index] ?? null
  }

  contains(token) {
    return class_tokens(this._element).includes(String(token))
  }

  add(...tokens) {
    set_class_tokens(this._element, unique([...class_tokens(this._element), ...tokens.map(String)]))
  }

  remove(...tokens) {
    const drop = new Set(tokens.map(String))
    set_class_tokens(this._element, class_tokens(this._element).filter((token) => !drop.has(token)))
  }

  toggle(token, force) {
    const name = String(token)
    const on = force === undefined ? !this.contains(name) : Boolean(force)
    if (on) this.add(name)
    else this.remove(name)
    return on
  }

  toString() {
    return this.value
  }

  [Symbol.iterator]() {
    return class_tokens(this._element)[Symbol.iterator]()
  }
}

const camel_to_kebab = (name) => name.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`)
const kebab_to_camel = (name) => name.replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())
const data_key = (name) => `data-${camel_to_kebab(String(name))}`

const make_dataset = (element) =>
  new Proxy(
    {},
    {
      get: (_, key) => element.getAttribute(data_key(key)) ?? undefined,
      set: (_, key, value) => {
        element.setAttribute(data_key(key), String(value))
        return true
      },
      has: (_, key) => element.hasAttribute(data_key(key)),
      deleteProperty: (_, key) => {
        element.removeAttribute(data_key(key))
        return true
      },
      ownKeys: () =>
        element.attributes
          .map((attribute) => attribute.name)
          .filter((name) => name.startsWith('data-'))
          .map((name) => kebab_to_camel(name.slice(5))),
      getOwnPropertyDescriptor: (_, key) => {
        const value = element.getAttribute(data_key(key))
        return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true }
      },
    },
  )

class Element extends Node {
  constructor(tagName, owner, namespaceURI = HTML_NS) {
    super(ELEMENT_NODE, owner)
    this._namespaceURI = namespaceURI
    this._attributes = new Map()
    this._classList = null
    this._dataset = null
    const qualified = namespaceURI === HTML_NS ? String(tagName).toLowerCase() : String(tagName)
    const colon = qualified.indexOf(':')
    this._prefix = colon < 0 ? null : qualified.slice(0, colon)
    this._localName = colon < 0 ? qualified : qualified.slice(colon + 1)
  }

  get namespaceURI() {
    return this._namespaceURI
  }

  get prefix() {
    return this._prefix
  }

  get localName() {
    return this._localName
  }

  get _qualified_name() {
    return this._prefix === null ? this._localName : `${this._prefix}:${this._localName}`
  }

  get tagName() {
    return this._namespaceURI === HTML_NS ? this._qualified_name.toUpperCase() : this._qualified_name
  }

  get nodeName() {
    return this.tagName
  }

  get id() {
    return this.getAttribute('id') ?? ''
  }

  set id(value) {
    this.setAttribute('id', value)
  }

  get className() {
    return this.getAttribute('class') ?? ''
  }

  set className(value) {
    this.setAttribute('class', value)
  }

  get classList() {
    return this._classList ?? (this._classList = new DOMTokenList(this))
  }

  get dataset() {
    return this._dataset ?? (this._dataset = make_dataset(this))
  }

  get attributes() {
    return [...this._attributes].map(([name, value]) => Object.freeze({ name, value }))
  }

  getAttribute(name) {
    const key = attribute_key(this, name)
    return this._attributes.has(key) ? this._attributes.get(key) : null
  }

  setAttribute(name, value) {
    this._attributes.set(attribute_key(this, name), String(value))
  }

  removeAttribute(name) {
    this._attributes.delete(attribute_key(this, name))
  }

  hasAttribute(name) {
    return this._attributes.has(attribute_key(this, name))
  }

  get innerHTML() {
    return dom_serialize_children(dom_content_container(this))
  }

  set innerHTML(html) {
    set_inner_html(this, dom_content_container(this), html)
  }

  get outerHTML() {
    return dom_serialize_html(this)
  }

  set outerHTML(html) {
    const parent = this.parentNode
    if (parent === null) throw new DOMException('The element has no parent.', 'NoModificationAllowedError')
    const fragment = owner_document(this).createDocumentFragment()
    dom_parse_fragment(String(html), parent.nodeType === DOCUMENT_NODE ? this : parent, fragment, owner_document(this))
    parent.replaceChild(fragment, this)
  }

  insertAdjacentElement(position, element) {
    const context = adjacent_context(this, position)
    if (context === null) return null
    if (!(element instanceof Node)) throw new TypeError('jsrex DOM: insertAdjacentElement expects a Node')
    context.parent.insertBefore(element, context.reference)
    return element
  }

  insertAdjacentText(position, text) {
    this.insertAdjacentElement(position, owner_document(this).createTextNode(String(text)))
  }

  insertAdjacentHTML(position, html) {
    const context = adjacent_context(this, position)
    if (context === null) throw new DOMException('The element has no parent.', 'NoModificationAllowedError')
    const fragment = owner_document(this).createDocumentFragment()
    dom_parse_fragment(String(html), parser_context(this, position), fragment, owner_document(this))
    context.parent.insertBefore(fragment, context.reference)
  }

  matches(selector) {
    return dom_matches(this, selector)
  }

  closest(selector) {
    for (let node = this; node !== null; node = node.parentElement) {
      if (dom_matches(node, selector)) return node
    }
    return null
  }

  _clone_shallow(owner) {
    const copy = new this.constructor(this._qualified_name, owner, this._namespaceURI)
    copy._attributes = new Map(this._attributes)
    return copy
  }
}

class HTMLElement extends Element {
  click() {
    this.dispatchEvent(new globalThis.Event('click', { bubbles: true, cancelable: true }))
  }
}

class DocumentFragment extends Node {
  constructor(owner) {
    super(DOCUMENT_FRAGMENT_NODE, owner)
  }

  get nodeName() {
    return '#document-fragment'
  }

  _clone_shallow(owner) {
    return new DocumentFragment(owner)
  }
}

class Document extends Node {
  constructor() {
    super(DOCUMENT_NODE, null)
    const html = new Element('html', this)
    html.appendChild(new Element('head', this))
    html.appendChild(new Element('body', this))
    this.appendChild(html)
  }

  get documentElement() {
    return this.children[0] ?? null
  }

  get head() {
    return this.querySelector('head')
  }

  get body() {
    return this.querySelector('body')
  }

  createElement(tagName) {
    return this.createElementNS(HTML_NS, String(tagName))
  }

  createElementNS(namespace, qualifiedName) {
    const ns = namespace === null || namespace === undefined ? null : String(namespace)
    const name = String(qualifiedName)
    const colon = name.indexOf(':')
    if (ns === null && colon >= 0) throw new DOMException('The namespace is null but the qualified name has a prefix.', 'NamespaceError')
    const prefix = colon < 0 ? null : name.slice(0, colon)
    const localName = colon < 0 ? name : name.slice(colon + 1)
    if (prefix !== null && (prefix === '' || localName === '')) throw new DOMException('The qualified name is malformed.', 'NamespaceError')
    return new (element_for(ns, localName))(name, this, ns)
  }

  createTextNode(data) {
    return new Text(data, this)
  }

  createComment(data) {
    return new Comment(String(data), this)
  }

  createDocumentType(name, publicId = '', systemId = '') {
    return new DocumentType(name, publicId, systemId, this)
  }

  createDocumentFragment() {
    return new DocumentFragment(this)
  }

  get implementation() {
    return this._implementation ?? (this._implementation = new DOMImplementation())
  }

  get doctype() {
    return this._childNodes.find((node) => node.nodeType === DOCUMENT_TYPE_NODE) ?? null
  }

  getElementById(id) {
    return dom_query_id(this, id)
  }
}
