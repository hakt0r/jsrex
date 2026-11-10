// `FormData`, installed at boot by `engine/boot.rs`. A flat ordered list of
// name/value entries; values are strings or `Blob`/`File`. The body parser that
// backs `Request.formData()`/`Response.formData()` lives in `js/rt/net/form.js`.
function installFormData(globalThis) {
  const asValue = (value, filename) => {
    if (!(value instanceof globalThis.Blob)) return String(value)
    if (filename === undefined) return value
    return new globalThis.File([value], filename, { type: value.type })
  }

  class FormData {
    constructor() {
      this._entries = []
    }

    append(name, value, filename) {
      this._entries.push({ name: String(name), value: asValue(value, filename) })
    }

    set(name, value, filename) {
      const key = String(name)
      const index = this._entries.findIndex((entry) => entry.name === key)
      if (index < 0) {
        this._entries.push({ name: key, value: asValue(value, filename) })
        return
      }
      this._entries[index] = { name: key, value: asValue(value, filename) }
      this._entries = this._entries.filter((entry, position) => position <= index || entry.name !== key)
    }

    delete(name) {
      const key = String(name)
      this._entries = this._entries.filter((entry) => entry.name !== key)
    }

    get(name) {
      const key = String(name)
      const entry = this._entries.find((candidate) => candidate.name === key)
      return entry ? entry.value : null
    }

    getAll(name) {
      const key = String(name)
      return this._entries.filter((entry) => entry.name === key).map((entry) => entry.value)
    }

    has(name) {
      const key = String(name)
      return this._entries.some((entry) => entry.name === key)
    }

    forEach(callback, thisArg) {
      for (const [name, value] of this) callback.call(thisArg, value, name, this)
    }

    *entries() {
      for (const entry of this._entries) yield [entry.name, entry.value]
    }

    *keys() {
      for (const entry of this._entries) yield entry.name
    }

    *values() {
      for (const entry of this._entries) yield entry.value
    }

    [Symbol.iterator]() {
      return this.entries()
    }
  }

  globalThis.FormData = FormData
}
installFormData(globalThis)
