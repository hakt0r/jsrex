// Normalize a Unix path / abstract address (or an inherited fd) to op fields.

export const unix_address = (address, options = {}) => {
  const allow_fd = options.fd === true
  if (address !== null && typeof address === 'object') {
    if (allow_fd && address.fd !== undefined && address.fd !== null) return { fd: Number(address.fd) }
    if (address.path !== undefined && address.path !== null) return { path: String(address.path) }
    if (address.abstract !== undefined && address.abstract !== null) return { abstract: String(address.abstract) }
  }
  if (typeof address === 'number' && allow_fd) return { fd: Number(address) }
  if (typeof address === 'string') return { path: address }
  return {}
}
