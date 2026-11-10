// `PerformanceObserver` / `PerformanceEntry`, installed at boot by
// `engine/boot.rs` after `web.js`. Observes the `mark`/`measure` entries the
// `performance` object records, through the `__perfObserve` seam that object
// installs. The batch of entries observed in one task is delivered to the
// callback on a microtask; `takeRecords()` drains it first. `buffered` is ignored
// — nothing replays entries recorded before `observe()`.
function installPerformanceObserver(globalThis) {
  const OBSERVABLE = ['mark', 'measure']

  class PerformanceEntry {
    constructor(entry) {
      this.name = entry.name
      this.entryType = entry.entryType
      this.startTime = entry.startTime
      this.duration = entry.duration
    }

    toJSON() {
      return { name: this.name, entryType: this.entryType, startTime: this.startTime, duration: this.duration }
    }
  }

  class PerformanceObserverEntryList {
    constructor(entries) {
      this._entries = entries
    }

    getEntries() {
      return this._entries.slice()
    }

    getEntriesByType(type) {
      return this._entries.filter((entry) => entry.entryType === type)
    }

    getEntriesByName(name, type) {
      return this._entries.filter((entry) => entry.name === name && (type === undefined || entry.entryType === type))
    }
  }

  class PerformanceObserver {
    constructor(callback) {
      if (typeof callback !== 'function') {
        throw new TypeError("Failed to construct 'PerformanceObserver': parameter 1 is not a function.")
      }
      this._callback = callback
      this._types = []
      this._pending = []
      this._scheduled = false
      this._unobserve = null
      this._bound = (entry) => this._receive(entry)
    }

    observe(options = {}) {
      const types = options.entryTypes ?? (options.type === undefined ? [] : [options.type])
      this._types = [...types].map(String).filter((type) => OBSERVABLE.includes(type))
      if (this._unobserve === null) this._unobserve = globalThis.__perfObserve(this._bound)
    }

    disconnect() {
      if (this._unobserve === null) return
      this._unobserve()
      this._unobserve = null
      this._pending = []
    }

    takeRecords() {
      const records = this._pending
      this._pending = []
      return records
    }

    _receive(entry) {
      if (!this._types.includes(entry.entryType)) return
      this._pending.push(new PerformanceEntry(entry))
      if (this._scheduled) return
      this._scheduled = true
      globalThis.queueMicrotask(() => this._flush())
    }

    _flush() {
      this._scheduled = false
      if (this._pending.length === 0) return
      const records = this._pending
      this._pending = []
      this._callback(new PerformanceObserverEntryList(records), this)
    }
  }

  globalThis.PerformanceEntry = PerformanceEntry
  globalThis.PerformanceObserver = PerformanceObserver
}
installPerformanceObserver(globalThis)
