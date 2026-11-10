// `crypto` (`getRandomValues`, `randomUUID`, `subtle`), installed at boot by
// `engine/boot.rs`. Key management lives in `web/crypto-keys.js`; this file owns
// the public surface and the operations (digest, sign/verify, encrypt/decrypt,
// deriveBits/deriveKey, wrapKey/unwrapKey).
function installCrypto(globalThis) {
  const ops = Deno.core.ops
  const K = globalThis.__cryptoKeys
  const KEYS = globalThis.__keys
  const encoder = new TextEncoder()
  const decoder = new TextDecoder()

  const MAX_RANDOM_BYTES = 65536
  const INTEGER_VIEWS = [
    Int8Array,
    Uint8Array,
    Uint8ClampedArray,
    Int16Array,
    Uint16Array,
    Int32Array,
    Uint32Array,
    BigInt64Array,
    BigUint64Array,
  ]
  const RSA_SCHEMES = { 'RSASSA-PKCS1-V1_5': 1, 'RSA-PSS': 2 }
  const ECDSA_HASHES = { 'P-256': 'SHA-256', 'P-384': 'SHA-384', 'P-521': 'SHA-512' }

  const isIntegerView = (value) => ArrayBuffer.isView(value) && INTEGER_VIEWS.some((type) => value instanceof type)

  const invalidAccess = (message) => {
    throw new DOMException(message, 'InvalidAccessError')
  }
  const notSupported = (message) => {
    throw new DOMException(message, 'NotSupportedError')
  }
  const operationError = (message) => {
    throw new DOMException(message, 'OperationError')
  }

  const toBytes = (data) => {
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    if (data instanceof ArrayBuffer) return new Uint8Array(data)
    throw new TypeError('crypto.subtle: data must be a BufferSource')
  }

  const buffer = (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)

  const getRandomValues = (array) => {
    if (!isIntegerView(array)) throw new TypeError('crypto.getRandomValues: expected an integer typed array')
    if (array.byteLength > MAX_RANDOM_BYTES) throw new DOMException('The request exceeds 65536 bytes', 'QuotaExceededError')
    const bytes = new Uint8Array(array.buffer, array.byteOffset, array.byteLength)
    bytes.set(ops.op_web_random(bytes.length))
    return array
  }

  const randomUUID = () => {
    const bytes = ops.op_web_random(16)
    bytes[6] = (bytes[6] & 0x0f) | 0x40
    bytes[8] = (bytes[8] & 0x3f) | 0x80
    const hex = new Array(16)
    for (let i = 0; i < 16; i++) hex[i] = bytes[i].toString(16).padStart(2, '0')
    const text = hex.join('')
    return `${text.slice(0, 8)}-${text.slice(8, 12)}-${text.slice(12, 16)}-${text.slice(16, 20)}-${text.slice(20)}`
  }

  const digest = async (algorithm, data) => {
    const id = K.hashId(algorithm)
    const result = ops.op_web_digest(id, toBytes(data))
    return buffer(result)
  }

  const requireUsage = (key, usage) => {
    if (!key.usages.includes(usage)) invalidAccess(`Key usages do not include ${usage}`)
  }

  const sign = async (algorithm, key, data) => {
    requireUsage(key, 'sign')
    const name = K.normalize(algorithm)
    if (name === 'HMAC') return buffer(ops.op_web_hmac_sign(K.hashId(key.algorithm.hash), key._material.secret, toBytes(data)))
    if (name === 'ECDSA') return buffer(signEcdsa(algorithm, key, data))
    if (name === 'ED25519') return buffer(ops.op_web_ed25519_sign(key._material.privateKey, toBytes(data)))
    if (RSA_SCHEMES[name] !== undefined) return buffer(signRsa(name, algorithm, key, data))
    notSupported(`Unsupported sign algorithm ${name}`)
  }

  const signEcdsa = (algorithm, key, data) => {
    const hash = K.hashName(algorithm.hash)
    const expected = ECDSA_HASHES[key.algorithm.namedCurve]
    if (hash !== expected) notSupported(`ECDSA with ${key.algorithm.namedCurve} requires ${expected}`)
    return ops.op_web_ecdsa_sign(K.CURVE_IDS[key.algorithm.namedCurve], key._material.privateKey, toBytes(data))
  }

  const rsaSalt = (name, hash, algorithm) =>
    name === 'RSA-PSS' ? (algorithm.saltLength ?? K.HASH_BITS[K.hashName(hash)] / 8) : 0

  const signRsa = (name, algorithm, key, data) => {
    const hash = algorithm.hash ?? key.algorithm.hash
    const salt = rsaSalt(name, hash, algorithm)
    return ops.op_web_rsa_sign(K.hashId(hash), RSA_SCHEMES[name], salt, key._material.privateKey, toBytes(data))
  }

  const verify = async (algorithm, key, signature, data) => {
    requireUsage(key, 'verify')
    const name = K.normalize(algorithm)
    if (name === 'HMAC') return ops.op_web_hmac_verify(K.hashId(key.algorithm.hash), key._material.secret, toBytes(data), toBytes(signature))
    if (name === 'ECDSA') return verifyEcdsa(algorithm, key, signature, data)
    if (name === 'ED25519') return ops.op_web_ed25519_verify(key._material.publicKey, toBytes(data), toBytes(signature))
    if (RSA_SCHEMES[name] !== undefined) {
      const hash = algorithm.hash ?? key.algorithm.hash
      const salt = rsaSalt(name, hash, algorithm)
      return ops.op_web_rsa_verify(K.hashId(hash), RSA_SCHEMES[name], salt, key._material.n, key._material.e, toBytes(data), toBytes(signature))
    }
    notSupported(`Unsupported verify algorithm ${name}`)
  }

  const verifyEcdsa = (algorithm, key, signature, data) => {
    const hash = K.hashName(algorithm.hash)
    const expected = ECDSA_HASHES[key.algorithm.namedCurve]
    if (hash !== expected) notSupported(`ECDSA with ${key.algorithm.namedCurve} requires ${expected}`)
    return ops.op_web_ecdsa_verify(K.CURVE_IDS[key.algorithm.namedCurve], key._material.publicKey, toBytes(data), toBytes(signature))
  }

  const encrypt = async (algorithm, key, data) => {
    requireUsage(key, 'encrypt')
    const name = K.normalize(algorithm)
    if (name === 'AES-GCM') {
      const aad = algorithm.additionalData ? toBytes(algorithm.additionalData) : new Uint8Array(0)
      return buffer(ops.op_web_aes_gcm_encrypt(key._material.secret, toBytes(algorithm.iv), aad, toBytes(data)))
    }
    if (name === 'AES-CBC') return buffer(ops.op_web_aes_cbc_encrypt(key._material.secret, toBytes(algorithm.iv), toBytes(data)))
    if (name === 'AES-CTR') return buffer(ops.op_web_aes_ctr(key._material.secret, toBytes(algorithm.counter), algorithm.length, toBytes(data)))
    if (name === 'RSA-OAEP') return buffer(ops.op_web_rsa_oaep_encrypt(K.hashId(algorithm.hash ?? key.algorithm.hash), key._material.n, key._material.e, toBytes(data)))
    notSupported(`${name} encryption is not supported`)
  }

  const decrypt = async (algorithm, key, data) => {
    requireUsage(key, 'decrypt')
    const name = K.normalize(algorithm)
    if (name === 'AES-GCM') {
      const aad = algorithm.additionalData ? toBytes(algorithm.additionalData) : new Uint8Array(0)
      return buffer(ops.op_web_aes_gcm_decrypt(key._material.secret, toBytes(algorithm.iv), aad, toBytes(data)))
    }
    if (name === 'AES-CBC') return buffer(ops.op_web_aes_cbc_decrypt(key._material.secret, toBytes(algorithm.iv), toBytes(data)))
    if (name === 'AES-CTR') return buffer(ops.op_web_aes_ctr(key._material.secret, toBytes(algorithm.counter), algorithm.length, toBytes(data)))
    if (name === 'RSA-OAEP') return buffer(ops.op_web_rsa_oaep_decrypt(K.hashId(algorithm.hash ?? key.algorithm.hash), key._material.privateKey, toBytes(data)))
    notSupported(`${name} decryption is not supported`)
  }

  const deriveBits = async (algorithm, baseKey, length) => {
    const name = K.normalize(algorithm)
    if (length === undefined || length === null) length = 0
    if (name === 'HKDF') {
      const salt = algorithm.salt ? toBytes(algorithm.salt) : new Uint8Array(0)
      const info = algorithm.info ? toBytes(algorithm.info) : new Uint8Array(0)
      return buffer(ops.op_web_hkdf(K.hashId(algorithm.hash), baseKey._material.secret, salt, info, length / 8))
    }
    if (name === 'PBKDF2') {
      const iterations = Number(algorithm.iterations)
      if (!Number.isInteger(iterations) || iterations < 1) operationError('PBKDF2 requires a positive iteration count')
      return buffer(ops.op_web_pbkdf2(K.hashId(algorithm.hash), baseKey._material.secret, toBytes(algorithm.salt), iterations, length / 8))
    }
    if (name === 'ECDH') return deriveAgreement(algorithm, baseKey, length, K.CURVE_IDS[baseKey.algorithm.namedCurve], scalarOf(baseKey))
    if (name === 'X25519') return deriveAgreement(algorithm, baseKey, length, K.CURVE_IDS.X25519, baseKey._material.privateKey)
    notSupported(`${name} deriveBits is not supported`)
  }

  const scalarOf = (key) => KEYS.parsePkcs8(key._material.privateKey).d

  const deriveAgreement = (algorithm, baseKey, length, curveId, scalar) => {
    if (length % 8 !== 0) operationError(`${baseKey.algorithm.name} deriveBits length must be a multiple of 8`)
    const peer = algorithm.public
    if (!peer || !peer._material || !peer._material.publicKey) throw new TypeError('deriveBits requires a public key')
    const shared = ops.op_web_ec_derive(curveId, scalar, peer._material.publicKey)
    return buffer(length ? shared.subarray(0, length / 8) : shared)
  }

  const deriveKey = async (algorithm, baseKey, derivedKeyType, extractable, usages = []) => {
    const bits = derivedBits(derivedKeyType)
    const raw = await deriveBits(algorithm, baseKey, bits)
    return K.importKey('raw', raw, derivedKeyType, extractable, usages)
  }

  const derivedBits = (derivedKeyType) => {
    const name = K.normalize(derivedKeyType)
    if (name === 'HMAC') return derivedKeyType.length ?? K.HASH_BITS[K.hashName(derivedKeyType.hash)]
    if (derivedKeyType.length) return derivedKeyType.length
    notSupported(`${name} cannot be a derived key type`)
  }

  const wrapKey = async (format, key, wrappingKey, wrapAlgorithm) => {
    requireUsage(wrappingKey, 'wrapKey')
    if (K.normalize(wrapAlgorithm) !== 'AES-KW') notSupported('only AES-KW key wrapping is supported')
    const exported = await K.exportKey(format, key)
    const bytes = format === 'jwk' ? encoder.encode(JSON.stringify(exported)) : toBytes(exported)
    return buffer(ops.op_web_aes_kw_wrap(wrappingKey._material.secret, bytes))
  }

  const unwrapKey = async (format, wrappedKey, unwrappingKey, unwrapAlgorithm, unwrappedKeyType, extractable, usages = []) => {
    requireUsage(unwrappingKey, 'unwrapKey')
    if (K.normalize(unwrapAlgorithm) !== 'AES-KW') notSupported('only AES-KW key unwrapping is supported')
    const plain = ops.op_web_aes_kw_unwrap(unwrappingKey._material.secret, toBytes(wrappedKey))
    const keyData = format === 'jwk' ? JSON.parse(decoder.decode(plain)) : buffer(plain)
    return K.importKey(format, keyData, unwrappedKeyType, extractable, usages)
  }

  const subtle = {
    digest,
    generateKey: K.generate,
    importKey: K.importKey,
    exportKey: K.exportKey,
    sign,
    verify,
    encrypt,
    decrypt,
    deriveBits,
    deriveKey,
    wrapKey,
    unwrapKey,
  }

  globalThis.CryptoKey = K.CryptoKey
  globalThis.crypto = { getRandomValues, randomUUID, subtle }
}
installCrypto(globalThis)
