export const join = (...parts) => parts.join('/').replace(/\/{2,}/g, '/')

export const dirname = (path) => {
  const at = path.lastIndexOf('/')
  return at <= 0 ? '' : path.slice(0, at)
}
