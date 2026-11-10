// Boot-internal half of `crypto.subtle`: `CryptoKey`, key generation and the
// raw/jwk/pkcs8/spki formats. Exposed on `globalThis.__cryptoKeys`; `crypto.js`
// installs the public surface and the sign/verify/encrypt/derive operations.
function installCryptoKeys(globalThis) {
  const ops = Deno.core.ops
  const keys = globalThis.__keys

  const HASH_IDS = { 'SHA-1': 1, 'SHA-256': 2, 'SHA-384': 3, 'SHA-512': 4 }
  const HASH_BITS = { 'SHA-1': 160, 'SHA-256': 256, 'SHA-384': 384, 'SHA-512': 512 }
  const CURVE_IDS = { 'P-256': 1, 'P-384': 2, 'X25519': 3, 'P-521': 4 }
  const CURVE_SIZES = { 'P-256': 32, 'P-384': 48, 'P-521': 66 }
  const EC_CURVES = new Set(['P-256', 'P-384', 'P-521'])
  const SECRET_ALGORITHMS = new Set(['HMAC', 'AES-GCM', 'AES-CBC', 'AES-CTR', 'AES-KW', 'HKDF', 'PBKDF2'])
  const RSA_ALGORITHMS = new Set(['RSASSA-PKCS1-V1_5', 'RSA-PSS', 'RSA-OAEP'])
  const AES_LENGTHS = {
    'AES-GCM': [128, 192, 256],
    'AES-CBC': [128, 192, 256],
    'AES-CTR': [128, 192, 256],
    'AES-KW': [128, 192, 256],
  }

  const { encode: b64urlEncode, decode: b64urlDecode } = globalThis.__b64url

  const notSupported = (message) => {
    throw new DOMException(message, 'NotSupportedError')
  }
  const invalidAccess = (message) => {
    throw new DOMException(message, 'InvalidAccessError')
  }
  const dataError = (message) => {
    throw new DOMException(message, 'DataError')
  }

  const toBytes = (data) => {
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    if (data instanceof ArrayBuffer) return new Uint8Array(data)
    throw new TypeError('key data must be a BufferSource')
  }

  const copyBytes = (data) => new Uint8Array(toBytes(data))

  const buffer = (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)

  const normalize = (algorithm) => {
    const name = typeof algorithm === 'string' ? algorithm : algorithm && algorithm.name
    if (name == null) throw new TypeError('crypto.subtle: an algorithm is required')
    return String(name).toUpperCase()
  }

  const hashName = (hash) => {
    if (hash == null) throw new TypeError('crypto.subtle: a hash is required')
    return typeof hash === 'string' ? hash.toUpperCase() : String(hash.name).toUpperCase()
  }

  const hashId = (hash) => {
    const id = HASH_IDS[hashName(hash)]
    if (id === undefined) notSupported(`Unsupported hash ${hashName(hash)}`)
    return id
  }

  const curveOf = (algorithm) => {
    const curve = String(algorithm.namedCurve)
    if (!EC_CURVES.has(curve)) notSupported(`Unsupported curve ${curve}`)
    return curve
  }

  const pointFrom = (x, y) => {
    const point = new Uint8Array(1 + x.length + y.length)
    point[0] = 0x04
    point.set(x, 1)
    point.set(y, 1 + x.length)
    return point
  }

  class CryptoKey {
    constructor(type, extractable, algorithm, usages, material) {
      this.type = type
      this.extractable = extractable
      this.algorithm = algorithm
      this.usages = usages
      Object.defineProperty(this, '_material', { value: material })
    }
  }

  const secretAlgorithm = (algorithm) => {
    const name = normalize(algorithm)
    if (name === 'HMAC') return { name, hash: { name: hashName(algorithm.hash) }, length: algorithm.length }
    return { name }
  }

  const generate = async (algorithm, extractable, usages = []) => {
    const name = normalize(algorithm)
    if (name === 'HMAC') return generateHmac(algorithm, extractable, usages)
    if (AES_LENGTHS[name]) return generateAes(name, algorithm, extractable, usages)
    if (RSA_ALGORITHMS.has(name)) return generateRsa(name, algorithm, extractable, usages)
    if (name === 'ECDSA' || name === 'ECDH') return generateEc(name, algorithm, extractable, usages)
    if (name === 'ED25519') return generateEd(extractable, usages)
    if (name === 'X25519') return generateX25519(extractable, usages)
    notSupported(`Unsupported algorithm ${name}`)
  }

  const generateHmac = (algorithm, extractable, usages) => {
    const length = algorithm.length ?? HASH_BITS[hashName(algorithm.hash)]
    const material = { secret: ops.op_web_random(Math.ceil(length / 8)) }
    const descriptor = { name: 'HMAC', hash: { name: hashName(algorithm.hash) }, length: material.secret.length * 8 }
    return new CryptoKey('secret', extractable, descriptor, usages, material)
  }

  const generateAes = (name, algorithm, extractable, usages) => {
    const length = algorithm.length
    if (!AES_LENGTHS[name].includes(length)) notSupported(`${name} key length ${length} is not supported`)
    const material = { secret: ops.op_web_random(length / 8) }
    return new CryptoKey('secret', extractable, { name, length }, usages, material)
  }

  const generateRsa = (name, algorithm, extractable, usages) => {
    const modulusLength = Number(algorithm.modulusLength)
    const publicExponent = algorithm.publicExponent ? copyBytes(algorithm.publicExponent) : Uint8Array.of(1, 0, 1)
    const pkcs8 = ops.op_web_rsa_generate(modulusLength, publicExponent)
    const parsed = keys.parsePkcs8(pkcs8)
    const descriptor = { name, modulusLength, publicExponent }
    if (algorithm.hash) descriptor.hash = { name: hashName(algorithm.hash) }
    return {
      privateKey: new CryptoKey('private', extractable, descriptor, usages, { privateKey: pkcs8, n: parsed.n, e: parsed.e }),
      publicKey: new CryptoKey('public', true, descriptor, usages, { n: parsed.n, e: parsed.e }),
    }
  }

  const generateEc = (name, algorithm, extractable, usages) => {
    const curve = curveOf(algorithm)
    const privateKey = ops.op_web_ecdsa_generate(CURVE_IDS[curve])
    const publicKey = ops.op_web_ec_public(CURVE_IDS[curve], privateKey)
    const descriptor = { name, namedCurve: curve }
    return {
      privateKey: new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey, curve }),
      publicKey: new CryptoKey('public', true, descriptor, usages, { publicKey, curve }),
    }
  }

  const generateEd = (extractable, usages) => {
    const privateKey = ops.op_web_ed25519_generate()
    const publicKey = ops.op_web_ed25519_public(privateKey)
    const descriptor = { name: 'ED25519' }
    return {
      privateKey: new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey }),
      publicKey: new CryptoKey('public', true, descriptor, usages, { publicKey }),
    }
  }

  const generateX25519 = (extractable, usages) => {
    const privateKey = ops.op_web_random(32)
    const publicKey = ops.op_web_x25519_public(privateKey)
    const descriptor = { name: 'X25519' }
    return {
      privateKey: new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey }),
      publicKey: new CryptoKey('public', true, descriptor, usages, { publicKey }),
    }
  }

  const importSecret = (format, keyData, algorithm, extractable, usages) => {
    const name = normalize(algorithm)
    const secret = format === 'jwk' ? b64urlDecode(keyData.k) : format === 'raw' ? copyBytes(keyData) : undefined
    if (secret === undefined) notSupported(`Unsupported ${name} key format ${format}`)
    if (AES_LENGTHS[name]) {
      if (secret.length !== 16 && secret.length !== 24 && secret.length !== 32) dataError(`${name} keys must be 128, 192 or 256 bits`)
      if (!AES_LENGTHS[name].includes(secret.length * 8)) notSupported(`${name} key length ${secret.length * 8} is not supported`)
      return new CryptoKey('secret', extractable, { name, length: secret.length * 8 }, usages, { secret })
    }
    return new CryptoKey('secret', extractable, secretAlgorithm(algorithm), usages, { secret })
  }

  const importKey = async (format, keyData, algorithm, extractable, usages = []) => {
    const name = normalize(algorithm)
    if (SECRET_ALGORITHMS.has(name)) return importSecret(format, keyData, algorithm, extractable, usages)
    if (name === 'ECDSA' || name === 'ECDH') return importEc(name, format, keyData, algorithm, extractable, usages)
    if (name === 'ED25519') return importEd(format, keyData, extractable, usages)
    if (name === 'X25519') return importX25519(format, keyData, extractable, usages)
    if (RSA_ALGORITHMS.has(name)) return importRsa(name, format, keyData, algorithm, extractable, usages)
    notSupported(`Unsupported algorithm ${name}`)
  }

  const importEc = (name, format, keyData, algorithm, extractable, usages) => {
    const curve = curveOf(algorithm)
    const descriptor = { name, namedCurve: curve }
    if (format === 'raw') return new CryptoKey('public', extractable, descriptor, usages, { publicKey: copyBytes(keyData), curve })
    if (format === 'spki') return new CryptoKey('public', extractable, descriptor, usages, { publicKey: spkiEcPoint(keyData, curve), curve })
    if (format === 'pkcs8') {
      const privateKey = copyBytes(keyData)
      const publicKey = ops.op_web_ec_public(CURVE_IDS[curve], privateKey)
      return new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey, curve })
    }
    if (format === 'jwk') {
      const point = pointFrom(b64urlDecode(keyData.x), b64urlDecode(keyData.y))
      if (keyData.d) {
        const privateKey = keys.ecPkcs8(curve, b64urlDecode(keyData.d), point)
        return new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey: point, curve })
      }
      return new CryptoKey('public', extractable, descriptor, usages, { publicKey: point, curve })
    }
    notSupported(`Unsupported EC key format ${format}`)
  }

  const spkiEcPoint = (keyData, curve) => {
    const parsed = keys.parseSpki(copyBytes(keyData))
    if (parsed.kind !== 'ec' || parsed.curve !== curve) dataError('Public key does not match the requested curve')
    return parsed.point
  }

  const importEd = (format, keyData, extractable, usages) => {
    const descriptor = { name: 'ED25519' }
    if (format === 'raw') return new CryptoKey('public', extractable, descriptor, usages, { publicKey: copyBytes(keyData) })
    if (format === 'spki') {
      const parsed = keys.parseSpki(copyBytes(keyData))
      return new CryptoKey('public', extractable, descriptor, usages, { publicKey: parsed.public })
    }
    if (format === 'pkcs8') {
      const privateKey = copyBytes(keyData)
      const publicKey = ops.op_web_ed25519_public(privateKey)
      return new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey })
    }
    if (format === 'jwk') {
      const publicKey = b64urlDecode(keyData.x)
      if (keyData.d) {
        const privateKey = keys.edPkcs8(b64urlDecode(keyData.d), publicKey)
        return new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey })
      }
      return new CryptoKey('public', extractable, descriptor, usages, { publicKey })
    }
    notSupported(`Unsupported Ed25519 key format ${format}`)
  }

  const importX25519 = (format, keyData, extractable, usages) => {
    const descriptor = { name: 'X25519' }
    if (format === 'raw') return new CryptoKey('public', extractable, descriptor, usages, { publicKey: copyBytes(keyData) })
    if (format === 'spki') {
      const parsed = keys.parseSpki(copyBytes(keyData))
      return new CryptoKey('public', extractable, descriptor, usages, { publicKey: parsed.public })
    }
    if (format === 'pkcs8') {
      const privateKey = copyBytes(keyData)
      const publicKey = ops.op_web_x25519_public(privateKey)
      return new CryptoKey('private', extractable, descriptor, usages, { privateKey, publicKey })
    }
    if (format === 'jwk') {
      const publicKey = b64urlDecode(keyData.x)
      if (keyData.d) return new CryptoKey('private', extractable, descriptor, usages, { privateKey: b64urlDecode(keyData.d), publicKey })
      return new CryptoKey('public', extractable, descriptor, usages, { publicKey })
    }
    notSupported(`Unsupported X25519 key format ${format}`)
  }

  const importRsa = (name, format, keyData, algorithm, extractable, usages) => {
    const descriptor = algorithm.hash ? { name, hash: { name: hashName(algorithm.hash) } } : { name }
    if (format === 'spki') {
      const parsed = keys.parseSpki(copyBytes(keyData))
      return new CryptoKey('public', extractable, descriptor, usages, { n: parsed.n, e: parsed.e })
    }
    if (format === 'pkcs8') {
      const privateKey = copyBytes(keyData)
      const parsed = keys.parsePkcs8(privateKey)
      return new CryptoKey('private', extractable, descriptor, usages, { privateKey, n: parsed.n, e: parsed.e })
    }
    if (format === 'jwk') {
      const n = b64urlDecode(keyData.n)
      const e = b64urlDecode(keyData.e)
      if (keyData.d) {
        const fields = {
          n,
          e,
          d: b64urlDecode(keyData.d),
          p: b64urlDecode(keyData.p),
          q: b64urlDecode(keyData.q),
          dp: b64urlDecode(keyData.dp),
          dq: b64urlDecode(keyData.dq),
          qi: b64urlDecode(keyData.qi),
        }
        return new CryptoKey('private', extractable, descriptor, usages, { privateKey: keys.rsaPkcs8(fields), n, e })
      }
      return new CryptoKey('public', extractable, descriptor, usages, { n, e })
    }
    notSupported(`Unsupported RSA key format ${format}`)
  }

  const exportKey = async (format, key) => {
    if (!key.extractable) invalidAccess('Key is not extractable')
    const name = key.algorithm.name
    if (key.type === 'secret') return exportSecret(format, key)
    if (name === 'ECDSA' || name === 'ECDH') return exportEc(format, key)
    if (name === 'ED25519') return exportEd(format, key)
    if (name === 'X25519') return exportX25519(format, key)
    if (RSA_ALGORITHMS.has(name)) return exportRsa(format, key)
    notSupported(`Unsupported algorithm ${name}`)
  }

  const jwkCommon = (key) => ({ ext: key.extractable, key_ops: key.usages })

  const exportSecret = (format, key) => {
    const secret = key._material.secret
    if (format === 'raw') return buffer(secret)
    if (format === 'jwk') return { kty: 'oct', k: b64urlEncode(secret), ...jwkCommon(key) }
    notSupported(`Unsupported symmetric key format ${format}`)
  }

  const exportEc = (format, key) => {
    const { privateKey, publicKey, curve } = key._material
    if (format === 'raw') {
      if (privateKey) invalidAccess('A private key cannot be exported as raw')
      return buffer(publicKey)
    }
    if (format === 'spki') return buffer(keys.spkiEc(curve, publicKey))
    if (format === 'pkcs8') {
      if (!privateKey) invalidAccess('A public key cannot be exported as pkcs8')
      return buffer(privateKey)
    }
    if (format === 'jwk') {
      const size = CURVE_SIZES[curve]
      const jwk = {
        kty: 'EC',
        crv: curve,
        x: b64urlEncode(publicKey.subarray(1, 1 + size)),
        y: b64urlEncode(publicKey.subarray(1 + size, 1 + 2 * size)),
        ...jwkCommon(key),
      }
      if (privateKey) jwk.d = b64urlEncode(keys.parsePkcs8(privateKey).d)
      return jwk
    }
    notSupported(`Unsupported EC key format ${format}`)
  }

  const exportEd = (format, key) => {
    const { privateKey, publicKey } = key._material
    if (format === 'raw') return buffer(publicKey)
    if (format === 'spki') return buffer(keys.spkiEd(publicKey))
    if (format === 'pkcs8') {
      if (!privateKey) invalidAccess('A public key cannot be exported as pkcs8')
      return buffer(privateKey)
    }
    if (format === 'jwk') {
      const jwk = { kty: 'OKP', crv: 'Ed25519', x: b64urlEncode(publicKey), ...jwkCommon(key) }
      if (privateKey) jwk.d = b64urlEncode(keys.parsePkcs8(privateKey).seed)
      return jwk
    }
    notSupported(`Unsupported Ed25519 key format ${format}`)
  }

  const exportX25519 = (format, key) => {
    const { privateKey, publicKey } = key._material
    if (format === 'raw') return buffer(publicKey)
    if (format === 'spki') return buffer(keys.spkiX25519(publicKey))
    if (format === 'pkcs8') {
      if (!privateKey) invalidAccess('A public key cannot be exported as pkcs8')
      return buffer(keys.x25519Pkcs8(privateKey, publicKey))
    }
    if (format === 'jwk') {
      const jwk = { kty: 'OKP', crv: 'X25519', x: b64urlEncode(publicKey), ...jwkCommon(key) }
      if (privateKey) jwk.d = b64urlEncode(privateKey)
      return jwk
    }
    notSupported(`Unsupported X25519 key format ${format}`)
  }

  const exportRsa = (format, key) => {
    const { privateKey, n, e } = key._material
    if (format === 'spki') return buffer(keys.spkiRsa(n, e))
    if (format === 'pkcs8') {
      if (!privateKey) invalidAccess('A public key cannot be exported as pkcs8')
      return buffer(privateKey)
    }
    if (format === 'jwk') {
      const jwk = { kty: 'RSA', n: b64urlEncode(n), e: b64urlEncode(e), ...jwkCommon(key) }
      if (privateKey) {
        const parsed = keys.parsePkcs8(privateKey)
        jwk.d = b64urlEncode(parsed.d)
        jwk.p = b64urlEncode(parsed.p)
        jwk.q = b64urlEncode(parsed.q)
        jwk.dp = b64urlEncode(parsed.dp)
        jwk.dq = b64urlEncode(parsed.dq)
        jwk.qi = b64urlEncode(parsed.qi)
      }
      return jwk
    }
    notSupported(`Unsupported RSA key format ${format}`)
  }

  globalThis.__cryptoKeys = {
    CryptoKey,
    HASH_BITS,
    CURVE_IDS,
    normalize,
    hashId,
    hashName,
    generate,
    importKey,
    exportKey,
  }
}
installCryptoKeys(globalThis)
