// Shared byte/hex helpers for the protocol fixtures.

export const hex_to_bytes = (hex) =>
  Uint8Array.from(hex.trim().split(/\s+/).map((byte) => parseInt(byte, 16)))

export const bytes_to_hex = (bytes) =>
  [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join(' ')
