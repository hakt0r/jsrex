import { isPointer, pointerHandle } from 'rt:ffi'
import { close_fd, shim_or_null } from '../fds.js'

const SHM_READ_WRITE = 0
const PROT_READ = 1, PROT_WRITE = 2, MAP_SHARED = 1
const the_null = () => null
const the_error = (error) => error
const the_minus_one = () => -1

export const live_pointer = (pointer) => isPointer(pointer) && pointerHandle(pointer) !== 0
export const mapping_for = (state, client, shmid) => {
  const table = client.shmMappings ?? (client.shmMappings = new Map())
  const mapping = table.get(shmid) ?? { kind: 'sysv', shmid, size: 0, pointer: null, attaches: 0, refs: 0, errorSent: false }
  if (table.has(shmid)) return mapping
  table.set(shmid, mapping)
  mapping.promise = map_sysv(state, mapping)
  return mapping
}
const map_sysv = async (state, mapping) => {
  const shim = await shim_or_null(state)
  if (shim === null) return null
  const size = await shim.shm_size(mapping.shmid).catch(the_minus_one)
  const pointer = size > 0 ? await shim.shmat_flags(mapping.shmid, SHM_READ_WRITE).catch(the_null) : null
  if (!live_pointer(pointer)) return null
  mapping.size = size, mapping.pointer = pointer
  if (mapping.attaches === 0 && mapping.refs === 0) try_unmap(state, mapping)
  return pointer
}
export const forget_mapping = (client, mapping) => {
  const table = client.shmMappings
  if (mapping.kind === 'sysv' && table !== undefined && table.get(mapping.shmid) === mapping) table.delete(mapping.shmid)
}
export const try_unmap = (state, mapping) => {
  if (mapping.attaches > 0 || mapping.refs > 0 || mapping.pointer === null) return
  const pointer = mapping.pointer
  mapping.pointer = null
  shim_or_null(state).then((shim) =>
    shim === null ? null : mapping.kind === 'mmap' ? shim.munmap(pointer, mapping.size) : shim.shmdt(pointer),
  ).catch(the_error)
}
export const mapping_pointer = async (state, mapping) =>
  mapping.pointer !== null || mapping.promise === undefined ? mapping.pointer : mapping.promise.catch(the_null)
const release_drawable = (state, drawable, mapping) => {
  if (mapping === undefined || drawable.shmMapping !== mapping) return
  drawable.shmMapping = undefined
  mapping.refs = Math.max(0, mapping.refs - 1)
  try_unmap(state, mapping)
}
export const bind_segment = (state, drawable, mapping) => {
  if (drawable.shmMapping === mapping) return
  release_drawable(state, drawable, drawable.shmMapping)
  drawable.shmMapping = mapping
  mapping.refs += 1
  drawable.release = () => release_drawable(state, drawable, mapping)
}
export const fd_mapping = (state, fd) => {
  const mapping = { kind: 'mmap', shmid: 0, size: 0, pointer: null, attaches: 0, refs: 0, errorSent: false }
  mapping.promise = map_fd(state, mapping, fd)
  return mapping
}
const map_fd = async (state, mapping, fd) => {
  const shim = await shim_or_null(state)
  if (shim === null) return close_fd(state, fd)
  let pointer = null
  let size = 0
  try {
    size = await Promise.resolve().then(() => shim.fd_size(fd)).catch(the_minus_one)
    pointer = size > 0
      ? await Promise.resolve()
        .then(() => shim.mmap(size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0))
        .catch(the_null)
      : null
  } finally {
    await Promise.resolve().then(() => shim.close(fd)).catch(the_error)
  }
  if (!live_pointer(pointer)) return null
  mapping.size = size
  mapping.pointer = pointer
  if (mapping.attaches === 0 && mapping.refs === 0) try_unmap(state, mapping)
  return pointer
}
