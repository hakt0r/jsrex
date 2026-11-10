// The node core of the headless DOM (`js/rt/web/dom.js` installs it). A node is
// an `EventTarget` with a parent pointer and an ordered child list; `Text` ends
// the hierarchy. Included after `selector.js`/`html.js` and before
// `dom/element.js`, which extends `Node`.
const ELEMENT_NODE = 1
const TEXT_NODE = 3
const COMMENT_NODE = 8
const DOCUMENT_NODE = 9
const DOCUMENT_TYPE_NODE = 10
const DOCUMENT_FRAGMENT_NODE = 11

const is_element = (node) => node !== null && node !== undefined && node.nodeType === ELEMENT_NODE
const owner_document = (node) => (node.nodeType === DOCUMENT_NODE ? node : node._ownerDocument ?? globalThis.document)
const unique = (items) => [...new Set(items)]

const is_present = (value) => value !== null && value !== undefined

const as_node = (document, value) => {
  if (typeof value === 'string') return document.createTextNode(value)
  if (value instanceof Node) return value
  throw new TypeError('jsrex DOM: expected a Node or string')
}

const to_nodes = (document, values) => values.filter(is_present).map((value) => as_node(document, value))

const remove_from_parent = (node) => {
  if (node._parent === null) return
  const siblings = node._parent._childNodes
  siblings.splice(siblings.indexOf(node), 1)
  node._parent = null
}

const adopt = (node, owner) => {
  node._ownerDocument = owner
  for (const child of node._childNodes) adopt(child, owner)
}

class Node extends globalThis.EventTarget {
  constructor(nodeType, owner) {
    super()
    this._nodeType = nodeType
    this._ownerDocument = owner
    this._parent = null
    this._childNodes = []
  }

  get nodeType() {
    return this._nodeType
  }

  get ownerDocument() {
    return this._ownerDocument
  }

  get parentNode() {
    return this._parent
  }

  get parentElement() {
    return is_element(this._parent) ? this._parent : null
  }

  get childNodes() {
    return this._childNodes.slice()
  }

  get children() {
    return this._childNodes.filter(is_element)
  }

  get childElementCount() {
    return this.children.length
  }

  get firstChild() {
    return this._childNodes[0] ?? null
  }

  get lastChild() {
    return this._childNodes[this._childNodes.length - 1] ?? null
  }

  get firstElementChild() {
    return this.children[0] ?? null
  }

  get lastElementChild() {
    const children = this.children
    return children[children.length - 1] ?? null
  }

  get nextSibling() {
    return this._sibling(1)
  }

  get previousSibling() {
    return this._sibling(-1)
  }

  get nextElementSibling() {
    return this._element_sibling(1)
  }

  get previousElementSibling() {
    return this._element_sibling(-1)
  }

  get isConnected() {
    let node = this
    while (node._parent !== null) node = node._parent
    return node._nodeType === DOCUMENT_NODE
  }

  _sibling(step) {
    if (this._parent === null) return null
    const siblings = this._parent._childNodes
    return siblings[siblings.indexOf(this) + step] ?? null
  }

  _element_sibling(step) {
    if (this._parent === null) return null
    const siblings = this._parent.children
    return siblings[siblings.indexOf(this) + step] ?? null
  }

  appendChild(node) {
    return this.insertBefore(node, null)
  }

  insertBefore(node, reference) {
    if (!(node instanceof Node)) throw new TypeError('jsrex DOM: insertBefore expects a Node')
    if (reference !== null && reference._parent !== this) {
      throw new DOMException('The node before which the new node is to be inserted is not a child of this node.', 'NotFoundError')
    }
    if (this.contains(node)) throw new DOMException('The new child element contains the parent.', 'HierarchyRequestError')
    if (node._nodeType === DOCUMENT_FRAGMENT_NODE) return this._insert_fragment(node, reference)
    remove_from_parent(node)
    adopt(node, owner_document(this))
    node._parent = this
    this._childNodes.splice(this._child_index(reference), 0, node)
    return node
  }

  _child_index(reference) {
    return reference === null ? this._childNodes.length : this._childNodes.indexOf(reference)
  }

  _insert_fragment(fragment, reference) {
    const index = this._child_index(reference)
    const moving = fragment._childNodes.slice()
    fragment._childNodes = []
    for (let offset = 0; offset < moving.length; offset++) {
      const child = moving[offset]
      adopt(child, owner_document(this))
      child._parent = this
      this._childNodes.splice(index + offset, 0, child)
    }
    return fragment
  }

  removeChild(node) {
    const index = this._childNodes.indexOf(node)
    if (index < 0) throw new DOMException('The node to be removed is not a child of this node.', 'NotFoundError')
    this._childNodes.splice(index, 1)
    node._parent = null
    return node
  }

  replaceChild(node, replaced) {
    const index = this._childNodes.indexOf(replaced)
    if (index < 0) throw new DOMException('The node to be replaced is not a child of this node.', 'NotFoundError')
    if (node === replaced) return replaced
    this._childNodes.splice(index, 1)
    replaced._parent = null
    this.insertBefore(node, this._childNodes[index] ?? null)
    return replaced
  }

  contains(node) {
    for (let current = node; current !== null; current = current._parent) {
      if (current === this) return true
    }
    return false
  }

  cloneNode(deep = false) {
    const copy = this._clone_shallow(owner_document(this))
    if (deep) for (const child of this._childNodes) copy.appendChild(child.cloneNode(true))
    return copy
  }

  remove() {
    if (this._parent !== null) this._parent.removeChild(this)
  }

  before(...nodes) {
    const parent = this._parent
    if (parent === null) return
    for (const node of to_nodes(owner_document(this), nodes)) parent.insertBefore(node, this)
  }

  after(...nodes) {
    const parent = this._parent
    if (parent === null) return
    const reference = this.nextSibling
    for (const node of to_nodes(owner_document(this), nodes)) parent.insertBefore(node, reference)
  }

  replaceWith(...nodes) {
    const parent = this._parent
    if (parent === null) return
    const replacements = to_nodes(owner_document(this), nodes)
    if (replacements.length === 0) return parent.removeChild(this)
    for (const node of replacements) parent.insertBefore(node, this)
    parent.removeChild(this)
  }

  get textContent() {
    return this._childNodes.map((child) => child.textContent).join('')
  }

  set textContent(value) {
    for (const child of this._childNodes) child._parent = null
    this._childNodes = []
    if (value !== null && value !== undefined && String(value) !== '') {
      this.appendChild(owner_document(this).createTextNode(value))
    }
  }

  querySelector(selector) {
    return dom_query_first(this, selector)
  }

  querySelectorAll(selector) {
    return dom_query_all(this, selector)
  }

  getElementsByTagName(name) {
    return dom_query_tag(this, name)
  }

  getElementsByClassName(names) {
    return dom_query_class(this, names)
  }

  // Bubbling dispatch on top of the shared `EventTarget`. Each node on the path
  // is dispatched in turn (target first, then ancestors) and `target` is pinned
  // to the original node so a listener always sees the real target. Capture
  // ordering and cross-node `stopPropagation` are the documented omissions.
  dispatchEvent(event) {
    if (!(event instanceof globalThis.Event)) {
      throw new TypeError("Failed to execute 'dispatchEvent' on 'Node': parameter 1 is not of type 'Event'.")
    }
    Object.defineProperty(event, 'target', { value: this, configurable: true })
    const path = [this]
    if (event.bubbles) for (let node = this._parent; node !== null; node = node._parent) path.push(node)
    let result = true
    for (const node of path) result = globalThis.EventTarget.prototype.dispatchEvent.call(node, event)
    event._target = this
    return result
  }
}

Node.ELEMENT_NODE = ELEMENT_NODE
Node.TEXT_NODE = TEXT_NODE
Node.COMMENT_NODE = COMMENT_NODE
Node.DOCUMENT_NODE = DOCUMENT_NODE
Node.DOCUMENT_TYPE_NODE = DOCUMENT_TYPE_NODE
Node.DOCUMENT_FRAGMENT_NODE = DOCUMENT_FRAGMENT_NODE

class Text extends Node {
  constructor(data, owner) {
    super(TEXT_NODE, owner)
    this._data = String(data)
  }

  get nodeName() {
    return '#text'
  }

  get data() {
    return this._data
  }

  set data(value) {
    this._data = String(value)
  }

  get nodeValue() {
    return this._data
  }

  set nodeValue(value) {
    this._data = value === null || value === undefined ? '' : String(value)
  }

  get textContent() {
    return this._data
  }

  set textContent(value) {
    this._data = value === null || value === undefined ? '' : String(value)
  }

  _clone_shallow(owner) {
    return new Text(this._data, owner)
  }
}

class Comment extends Node {
  constructor(data, owner) {
    super(COMMENT_NODE, owner)
    this._data = String(data)
  }

  get nodeName() {
    return '#comment'
  }

  get data() {
    return this._data
  }

  set data(value) {
    this._data = String(value)
  }

  get nodeValue() {
    return this._data
  }

  set nodeValue(value) {
    this._data = value === null || value === undefined ? '' : String(value)
  }

  get textContent() {
    return this._data
  }

  set textContent(value) {
    this._data = value === null || value === undefined ? '' : String(value)
  }

  _clone_shallow(owner) {
    return new Comment(this._data, owner)
  }
}

class DocumentType extends Node {
  constructor(name, publicId, systemId, owner) {
    super(DOCUMENT_TYPE_NODE, owner)
    this._name = String(name)
    this._publicId = String(publicId)
    this._systemId = String(systemId)
  }

  get nodeName() {
    return this._name
  }

  get name() {
    return this._name
  }

  get publicId() {
    return this._publicId
  }

  get systemId() {
    return this._systemId
  }

  get textContent() {
    return ''
  }

  set textContent(value) {}

  _clone_shallow(owner) {
    return new DocumentType(this._name, this._publicId, this._systemId, owner)
  }
}
