// WHATWG `DOMException`, installed at boot by `engine/boot.rs` (inlined into
// `BOOTSTRAP_JS`). Lightweight: the name, the legacy numeric `code`, and the
// message. Referenced by `js/rt/async/abort.js` and the `crypto` surface.
function installDomException(globalThis) {
  const CODES = {
    IndexSizeError: 1,
    HierarchyRequestError: 3,
    WrongDocumentError: 4,
    InvalidCharacterError: 5,
    NoModificationAllowedError: 7,
    NotFoundError: 8,
    NotSupportedError: 9,
    InUseAttributeError: 10,
    InvalidStateError: 11,
    SyntaxError: 12,
    InvalidModificationError: 13,
    NamespaceError: 14,
    InvalidAccessError: 15,
    SecurityError: 18,
    NetworkError: 19,
    AbortError: 20,
    QuotaExceededError: 22,
    TimeoutError: 23,
    DataCloneError: 25,
  }

  class DOMException extends Error {
    constructor(message = '', name = 'Error') {
      super(message)
      this.name = name
      this.code = CODES[name] ?? 0
    }
  }

  globalThis.DOMException = DOMException
}
installDomException(globalThis)
