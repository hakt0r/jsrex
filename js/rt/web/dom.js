// A minimal, headless DOM, installed at boot by `engine/boot.rs` (inlined into
// `BOOTSTRAP_JS`, after `events.js` and `dom-exception.js`). It is a
// deliberately small, honest subset of WHATWG DOM: enough to build, mutate and
// inspect a document without a browser. It renders nothing; the opt-in webview
// is a separate host.
//
// Layout (all fragments share one boot scope; include in this order):
//   dom/selector.js       the CSS selector parser
//   dom/selector-match.js the CSS selector matcher (query/matches/closest)
//   dom/html.js           the HTML serialiser
//   dom/node.js           `Node`/`Text`/`Comment`/`DocumentType`, the tree core
//   dom/element.js        `Element`/`HTMLElement`/`Document`/`DocumentFragment`
//   dom/template.js       `HTMLTemplateElement` (extends `HTMLElement`)
//   dom/parser.js         native HTML parse, `DOMParser`, `XMLSerializer`
//   dom.js                this installer (must be last: it instantiates `document`)
//
// Documented subset bounds (a limit, not a bug):
//   - no layout, rendering, CSSOM or computed style;
//   - `childNodes`/`children`/`querySelectorAll` return static Arrays, not live
//     NodeLists — re-read them after a mutation;
//   - events bubble through the shared `EventTarget`, but capture listeners run
//     in bubble order and `stopPropagation` cannot stop ancestors: a standalone
//     `EventTarget` resets its stop flags after every target;
//   - `innerHTML`/`insertAdjacentHTML` use the native HTML5 tree builder
//     (`op_web_parse_html`), so implied tags, foster parenting and RAWTEXT are
//     correct; selectors only the subset in `dom/selector.js`.
function installDom(globalThis) {
  const document = new Document()
  globalThis.document = document
  globalThis.Node = Node
  globalThis.Element = Element
  globalThis.HTMLElement = HTMLElement
  globalThis.Text = Text
  globalThis.Comment = Comment
  globalThis.DocumentType = DocumentType
  globalThis.DocumentFragment = DocumentFragment
  globalThis.Document = Document
  globalThis.DOMTokenList = DOMTokenList
  globalThis.HTMLTemplateElement = HTMLTemplateElement
  globalThis.DOMParser = DOMParser
  globalThis.XMLSerializer = XMLSerializer
  globalThis.DOMImplementation = DOMImplementation
}
installDom(globalThis)
