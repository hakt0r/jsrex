// properties — per-window property storage with Replace/Prepend/Append.

const concat = (left, right) => {
  const out = new Uint8Array(left.length + right.length)
  out.set(left, 0)
  out.set(right, left.length)
  return out
}

export const ensure_properties = (window) => {
  if (window.properties === undefined) window.properties = new Map()
  return window.properties
}

export const change_property = (state, window, atom, type, format, data, mode) => {
  const store = ensure_properties(window)
  if (type === 0) {
    store.delete(atom)
    return
  }
  const existing = store.get(atom)
  if (mode === 1) data = concat(data, existing?.data ?? new Uint8Array(0))
  else if (mode === 2) data = concat(existing?.data ?? new Uint8Array(0), data)
  store.set(atom, { type, format, data })
}

export const delete_property = (window, atom) => ensure_properties(window).delete(atom)

export const get_property = (window, atom) => ensure_properties(window).get(atom) ?? null

export const list_properties = (window) => [...ensure_properties(window).keys()]

/** Rotate the values of `atoms` on `window` by `delta`, in place. */
export const rotate_properties = (window, atoms, delta) => {
  const store = ensure_properties(window)
  const values = atoms.map((atom) => store.get(atom) ?? null)
  const count = atoms.length
  if (count === 0) return
  const offset = ((delta % count) + count) % count
  for (let i = 0; i < count; i++) {
    const value = values[(i - offset + count) % count]
    if (value === null) store.delete(atoms[i])
    else store.set(atoms[i], value)
  }
}
