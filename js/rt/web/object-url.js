// `URL.createObjectURL` / `URL.revokeObjectURL`, installed at boot by
// `engine/boot.rs` after `url.js` and `blob.js`. A process-local registry maps an
// opaque id to the `Blob`/`File` it stands for; the `blob:` URL is the handle.
//
// Lifetime: a URL is valid until `revokeObjectURL(url)` or process exit — nothing
// else reclaims an entry. A `blob:` URL can NOT be consumed by `fetch`: jsrex's
// `fetch` resolves only `http(s)`/`file`, and `URL` parses `blob:` as an opaque
// path with no host. It exists for `Blob`-handoff code, not as a fetchable
// resource.
function installObjectUrl(globalThis) {
  const URL = globalThis.URL
  const objects = new Map()
  let nextId = 1

  const createObjectURL = (object) => {
    if (!(object instanceof globalThis.Blob)) {
      throw new TypeError("Failed to execute 'createObjectURL' on 'URL': Overload resolution failed")
    }
    const id = `jsrex/${nextId++}`
    objects.set(id, object)
    return `blob:${id}`
  }

  const revokeObjectURL = (url) => {
    const text = String(url)
    if (text.startsWith('blob:')) objects.delete(text.slice('blob:'.length))
  }

  URL.createObjectURL = createObjectURL
  URL.revokeObjectURL = revokeObjectURL
}
installObjectUrl(globalThis)
