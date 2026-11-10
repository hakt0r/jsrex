// `<template>` as `HTMLTemplateElement` (WHATWG HTML). The element's parsed
// children live in a separate `DocumentFragment` exposed as `.content`, never in
// the element's own `childNodes`; `dom/html.js` and the `innerHTML` accessor route
// through `dom_content_container`, and cloning copies the content subtree. Included
// after `dom/element.js` (it extends `HTMLElement`) and before `dom.js`, which
// instantiates the document.
class HTMLTemplateElement extends HTMLElement {
  constructor(tagName, owner, namespaceURI) {
    super(tagName, owner, namespaceURI)
    this._content = new DocumentFragment(owner)
  }

  get content() {
    return this._content
  }

  cloneNode(deep = false) {
    const copy = this._clone_shallow(owner_document(this))
    if (deep) for (const child of this._content._childNodes) copy._content.appendChild(child.cloneNode(true))
    return copy
  }
}
