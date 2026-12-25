// fds — one shim resolver and close route for descriptor-owning handlers.

const the_null = () => null
const the_error = (error) => error

const close_with = (shim, fd) =>
  Promise.resolve().then(() => shim.close(fd)).catch(the_error)

const pending_of = (state) => state.pendingFdCloses ?? (state.pendingFdCloses = [])

const drain_pending = async (state, shim) => {
  const pending = state.pendingFdCloses
  if (pending === undefined || pending.length === 0) return null
  state.pendingFdCloses = []
  for (const fd of pending) await close_with(shim, fd)
  return null
}

const loaders_of = (state) => {
  const ext = state.hooks?.ext
  const loaders = []
  const dri3 = ext?.dri3?.load_shim
  const shm = ext?.shm?.load
  if (typeof dri3 === 'function') loaders.push(dri3)
  if (typeof shm === 'function' && shm !== dri3) loaders.push(shm)
  return loaders
}

const load_first = async (state) => {
  for (const load of loaders_of(state)) {
    const shim = await Promise.resolve().then(() => load(state)).catch(the_null)
    if (shim !== null && shim !== undefined) return shim
  }
  return null
}

export const shim_of = (state) => {
  if (state.fdShim === undefined) {
    state.fdShim = load_first(state).then(async (shim) => {
      if (shim === null) {
        state.fdShim = undefined
        return null
      }
      await drain_pending(state, shim)
      return shim
    })
  }
  return state.fdShim
}

export const shim_or_null = (state) => shim_of(state).catch(the_null)

export const flush_pending_fds = (state) => shim_of(state).then(() => null).catch(the_error)

export const close_fd = async (state, fd) => {
  if (!(fd >= 0)) return null
  const shim = await shim_or_null(state)
  if (shim === null) {
    pending_of(state).push(fd)
    return null
  }
  await drain_pending(state, shim)
  await close_with(shim, fd)
  return null
}

export const close_fds = async (state, fds) => {
  for (const fd of fds ?? []) await close_fd(state, fd)
  return null
}
