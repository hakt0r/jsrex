// sync-fence — fence state and the client waits a trigger releases.

import { free_resource } from 'rt:x11/server/resources.js'

const NOT_TRIGGERED = 'match'

const waits_of = (state) => state.syncFenceAwaits ?? (state.syncFenceAwaits = [])

const release_waits = (state, fence) => {
  state.syncFenceAwaits = waits_of(state).filter((wait) => !wait.fences.includes(fence))
  return null
}

const release_fence = (state, fence) => {
  set_fence_triggered(state, fence, false)
  return release_waits(state, fence)
}

export const create_fence = (state, client, id, drawable, triggered) => {
  if (state.resources.has(id)) return 'id'
  const fence = { type: 'fence', id, owner: client.id, drawable, triggered }
  fence.release = () => release_fence(state, fence)
  state.resources.set(id, fence)
  return null
}

export const destroy_fence = (state, fence) => {
  free_resource(state, fence.id)
  return null
}

export const reset_fence = (fence) => {
  if (fence.triggered !== true) return NOT_TRIGGERED
  fence.triggered = false
  return null
}

export const set_fence_triggered = (state, fence, triggered) => {
  fence.triggered = triggered
  if (triggered === true) release_waits(state, fence)
  return null
}

export const add_await_fence = (state, client, fences) => {
  if (fences.some((fence) => fence.triggered === true)) return null
  waits_of(state).push({ client, fences })
  return null
}
