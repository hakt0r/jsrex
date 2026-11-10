// Boot-internal DER glue between the `crypto` surface's JWK components and the
// PKCS#8/SPKI byte forms `ring` consumes. Exposed on `globalThis.__keys`.
function installKeys(globalThis) {
  const { read, readAll, concat, encode, sequence, octetString, bitString, oid, NULL, integer, unsigned, leftPad } =
    globalThis.__der

  const OID_EC_PUBLIC_KEY = Uint8Array.of(0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01)
  const OID_P256 = Uint8Array.of(0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07)
  const OID_P384 = Uint8Array.of(0x2b, 0x81, 0x04, 0x00, 0x22)
  const OID_P521 = Uint8Array.of(0x2b, 0x81, 0x04, 0x00, 0x23)
  const OID_RSA = Uint8Array.of(0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01)
  const OID_ED25519 = Uint8Array.of(0x2b, 0x65, 0x70)
  const OID_X25519 = Uint8Array.of(0x2b, 0x65, 0x6e)

  const CURVE_OIDS = { 'P-256': OID_P256, 'P-384': OID_P384, 'P-521': OID_P521 }
  const CURVE_SIZES = { 'P-256': 32, 'P-384': 48, 'P-521': 66 }

  const bytesEqual = (a, b) => a.length === b.length && a.every((byte, i) => byte === b[i])

  const curveName = (bytes) => {
    if (bytesEqual(bytes, OID_P256)) return 'P-256'
    if (bytesEqual(bytes, OID_P384)) return 'P-384'
    if (bytesEqual(bytes, OID_P521)) return 'P-521'
    return undefined
  }

  const ecPkcs8 = (curve, d, point) => {
    const curveOid = CURVE_OIDS[curve]
    const inner = sequence(
      integer(Uint8Array.of(1)),
      octetString(leftPad(d, CURVE_SIZES[curve])),
      encode(0xa0, oid(curveOid)),
      encode(0xa1, bitString(point)),
    )
    return sequence(integer(Uint8Array.of(0)), sequence(oid(OID_EC_PUBLIC_KEY), oid(curveOid)), octetString(inner))
  }

  const edPkcs8 = (seed, publicKey) =>
    sequence(
      integer(Uint8Array.of(1)),
      sequence(oid(OID_ED25519)),
      octetString(octetString(leftPad(seed, 32))),
      encode(0x81, concat(Uint8Array.of(0), publicKey)),
    )

  const x25519Pkcs8 = (scalar, publicKey) =>
    sequence(
      integer(Uint8Array.of(1)),
      sequence(oid(OID_X25519)),
      octetString(octetString(leftPad(scalar, 32))),
      encode(0x81, concat(Uint8Array.of(0), publicKey)),
    )

  const rsaPkcs8 = (jwk) => {
    const privateKey = sequence(
      integer(Uint8Array.of(0)),
      integer(jwk.n),
      integer(jwk.e),
      integer(jwk.d),
      integer(jwk.p),
      integer(jwk.q),
      integer(jwk.dp),
      integer(jwk.dq),
      integer(jwk.qi),
    )
    return sequence(integer(Uint8Array.of(0)), sequence(oid(OID_RSA), NULL), octetString(privateKey))
  }

  const spkiEc = (curve, point) => sequence(sequence(oid(OID_EC_PUBLIC_KEY), oid(CURVE_OIDS[curve])), bitString(point))

  const spkiEd = (publicKey) => sequence(sequence(oid(OID_ED25519)), bitString(publicKey))

  const spkiX25519 = (publicKey) => sequence(sequence(oid(OID_X25519)), bitString(publicKey))

  const spkiRsa = (n, e) => sequence(sequence(oid(OID_RSA), NULL), bitString(sequence(integer(n), integer(e))))

  const parseSpki = (bytes) => {
    const [algorithm, subject] = readAll(read(bytes).content)
    const algorithmOids = readAll(algorithm.content)
    const key = subject.content.subarray(1)
    const id = algorithmOids[0].content
    if (bytesEqual(id, OID_ED25519)) return { kind: 'ed', public: key }
    if (bytesEqual(id, OID_X25519)) return { kind: 'x25519', public: key }
    if (bytesEqual(id, OID_RSA)) return { kind: 'rsa-public', ...parseRsaPublic(key) }
    if (bytesEqual(id, OID_EC_PUBLIC_KEY)) return { kind: 'ec', curve: curveName(algorithmOids[1].content), point: key }
    throw new DOMException('Unsupported public key algorithm', 'NotSupportedError')
  }

  const parseRsaPublic = (bytes) => {
    const [n, e] = readAll(read(bytes).content)
    return { n: unsigned(n.content), e: unsigned(e.content) }
  }

  const parsePkcs8 = (bytes) => {
    const [algorithm, privateKey] = readAll(read(bytes).content).slice(1)
    const id = readAll(algorithm.content)[0].content
    if (bytesEqual(id, OID_ED25519)) return parseEdPkcs8(privateKey)
    if (bytesEqual(id, OID_X25519)) return { ...parseEdPkcs8(privateKey), kind: 'x25519' }
    if (bytesEqual(id, OID_RSA)) return parseRsaPkcs8(privateKey)
    if (bytesEqual(id, OID_EC_PUBLIC_KEY)) return parseEcPkcs8(algorithm, privateKey)
    throw new DOMException('Unsupported private key algorithm', 'NotSupportedError')
  }

  const parseEdPkcs8 = (privateKey) => {
    const seed = read(privateKey.content).content
    return { kind: 'ed', seed: unsigned(seed) }
  }

  const parseRsaPkcs8 = (privateKey) => {
    const [, n, e, d, p, q, dp, dq, qi] = readAll(read(privateKey.content).content)
    const values = [n, e, d, p, q, dp, dq, qi].map((element) => unsigned(element.content))
    const [modulus, exponent, privateExponent, prime1, prime2, exp1, exp2, coefficient] = values
    return {
      kind: 'rsa',
      n: modulus,
      e: exponent,
      d: privateExponent,
      p: prime1,
      q: prime2,
      dp: exp1,
      dq: exp2,
      qi: coefficient,
    }
  }

  const parseEcPkcs8 = (algorithm, privateKey) => {
    const curve = curveName(readAll(algorithm.content)[1].content)
    const fields = readAll(read(privateKey.content).content)
    const d = unsigned(fields[1].content)
    const publicField = fields.find((field) => field.tag === 0xa1)
    const point = publicField ? read(publicField.content).content.subarray(1) : undefined
    return { kind: 'ec', curve, d, point }
  }

  globalThis.__keys = {
    ecPkcs8,
    edPkcs8,
    x25519Pkcs8,
    rsaPkcs8,
    spkiEc,
    spkiEd,
    spkiX25519,
    spkiRsa,
    parseSpki,
    parsePkcs8,
  }
}
installKeys(globalThis)
