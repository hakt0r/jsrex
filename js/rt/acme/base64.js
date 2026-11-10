const encoder = new TextEncoder()
const CHUNK = 0x8000

const binary = (bytes) => {
  let text = ''
  for (let index = 0; index < bytes.length; index += CHUNK) {
    text += String.fromCharCode(...bytes.subarray(index, index + CHUNK))
  }
  return text
}

const bytes_of = (input) =>
  typeof input === 'string' ? encoder.encode(input) : input instanceof Uint8Array ? input : new Uint8Array(input)

export const b64url = (input) =>
  btoa(binary(bytes_of(input))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')

export const json64 = (value) => b64url(JSON.stringify(value))
