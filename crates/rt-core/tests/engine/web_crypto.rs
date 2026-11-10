use super::support::run_bounded;

/// `crypto.subtle`: sign/verify, the AES modes, the KDFs, key agreement and the
/// key formats. Each test boots the real engine and runs one module to
/// completion, time-boxed by `run_bounded`.
#[test]
fn crypto_sign_verify_round_trips() {
    run_bounded("web-sign", SIGN_VERIFY_JS);
}

#[test]
fn crypto_aes_gcm_round_trip() {
    run_bounded("web-aes", AES_GCM_JS);
}

#[test]
fn crypto_aes_192_gcm_known_answer() {
    run_bounded("web-aes-192", AES_192_GCM_JS);
}

#[test]
fn crypto_derive_bits() {
    run_bounded("web-derive", DERIVE_JS);
}

#[test]
fn crypto_aes_cbc_and_ctr() {
    run_bounded("web-aes-modes", AES_MODES_JS);
}

#[test]
fn crypto_aes_kw_wraps_keys() {
    run_bounded("web-aes-kw", AES_KW_JS);
}

#[test]
fn crypto_key_agreement() {
    run_bounded("web-agreement", AGREEMENT_JS);
}

#[test]
fn crypto_key_formats_round_trip() {
    run_bounded("web-keyformats", KEY_FORMATS_JS);
}

#[test]
fn crypto_ec_p521() {
    run_bounded("web-ec-p521", EC_P521_JS);
}

#[test]
fn crypto_rsa_sha1_and_pss_salt() {
    run_bounded("web-rsa-sha1", RSA_SHA1_JS);
}

const AES_192_GCM_JS: &str = r#"
const key = await crypto.subtle.importKey("raw", hexToBytes("000102030405060708090a0b0c0d0e0f1011121314151617"), { name: "AES-GCM" }, false, ["encrypt", "decrypt"])
eq(key.algorithm.length, 192, "AES-192-GCM key length")
const generated = await crypto.subtle.generateKey({ name: "AES-GCM", length: 192 }, true, ["encrypt", "decrypt"])
eq(generated.algorithm.length, 192, "AES-192-GCM generateKey accepts 192 bits")
const iv = hexToBytes("000102030405060708090a0b")
const aad = utf8("aad-data")
const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: aad }, key, utf8("hello aes-192-gcm!"))
eq(hex(sealed), "8e9c4ef7f699a86ba31eedbbcd84bb1363beecd3f2b885c5624d770ce296f8646df4", "AES-192-GCM matches the WebCrypto known-answer vector")
eq(decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, sealed)), "hello aes-192-gcm!", "AES-192-GCM round-trip")
const tampered = sealed.slice(0)
new Uint8Array(tampered)[0] ^= 1
ok((await rejection(crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, tampered))) instanceof Error, "AES-192-GCM rejects a bad tag")
"#;

const EC_P521_JS: &str = r#"
const kp = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-521" }, true, ["sign", "verify"])
eq(kp.privateKey.algorithm.namedCurve, "P-521", "P-521 namedCurve")
const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-512" }, kp.privateKey, utf8("hello"))
eq(sig.byteLength, 132, "P-521 signature is r||s (132 bytes)")
ok(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-512" }, kp.publicKey, sig, utf8("hello")), "P-521 verify accepts")
ok(!(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-512" }, kp.publicKey, sig, utf8("other"))), "P-521 verify rejects")
eq((await crypto.subtle.exportKey("jwk", kp.publicKey)).crv, "P-521", "P-521 JWK crv")
const spki = await crypto.subtle.exportKey("spki", kp.publicKey)
ok((await crypto.subtle.importKey("spki", spki, { name: "ECDSA", namedCurve: "P-521" }, true, ["verify"])).algorithm.namedCurve === "P-521", "P-521 spki round-trips")

const nodeKey = await crypto.subtle.importKey("pkcs8", hexToBytes("3081ee020100301006072a8648ce3d020106052b810400230481d63081d302010104420021cf683ab1f36074bbc41dd6c18dfcf2c243d845669baa80c504cfab9f1d66b24d693c37591e20b971765a4e021579204717a5f5a545e08915abc52b482043b67fa181890381860004009c6ebd4c534cede0ebf6466673f4b8d39e8e21977a2bf8005b496ded553299a5192c5bd24f14ba1d11440aa7c9adec764a918e8b89248fe74a0951e4eb593a533f014e16eeae868e55ad3f02969260a5c8706148ea03b8403d04f23ca3b725a076942c0e21dade1d8a06cffb567ec25db598d50c794c9816e0a0cda61d097024289c81"), { name: "ECDSA", namedCurve: "P-521" }, false, ["verify"])
ok(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-512" }, nodeKey, hexToBytes("01f6cb9a0be60d7ceb255678ea18e61b60935ac0b898313908c03395899a2cbbd51db65bafa9e5ee476ee08b45b9423c1a749158f2f97e0d85bf23f6a9236ffc47ff01c0a2d47147fa308a86697a7d59e684a28f74fba8f9e3ec9e8cab46ea5c599ea60ecafaf0c9e1a0f7c9ba4f156da769752e7f996297c5137f32286fefc772ddb9ce"), utf8("p521 interop message")), "P-521 verify matches a Node signature")

const a = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-521" }, true, ["deriveBits"])
const b = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-521" }, true, ["deriveBits"])
const s1 = await crypto.subtle.deriveBits({ name: "ECDH", public: b.publicKey }, a.privateKey, 528)
const s2 = await crypto.subtle.deriveBits({ name: "ECDH", public: a.publicKey }, b.privateKey, 528)
eq(s1.byteLength, 66, "ECDH P-521 secret is 66 bytes")
eq(hex(s1), hex(s2), "ECDH P-521 agreement is symmetric")
"#;

const RSA_SHA1_JS: &str = r#"
const params = { modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-1" }
const pkcs1 = await crypto.subtle.generateKey({ name: "RSASSA-PKCS1-v1_5", ...params }, true, ["sign", "verify"])
const pkcs1Sig = await crypto.subtle.sign({ name: "RSASSA-PKCS1-v1_5" }, pkcs1.privateKey, utf8("hello"))
ok(await crypto.subtle.verify({ name: "RSASSA-PKCS1-v1_5" }, pkcs1.publicKey, pkcs1Sig, utf8("hello")), "RSASSA-PKCS1-v1_5 SHA-1 verify accepts")
ok(!(await crypto.subtle.verify({ name: "RSASSA-PKCS1-v1_5" }, pkcs1.publicKey, pkcs1Sig, utf8("other"))), "RSASSA-PKCS1-v1_5 SHA-1 verify rejects")

const pss = await crypto.subtle.generateKey({ name: "RSA-PSS", ...params }, true, ["sign", "verify"])
const pssSig = await crypto.subtle.sign({ name: "RSA-PSS", saltLength: 20 }, pss.privateKey, utf8("hello"))
ok(await crypto.subtle.verify({ name: "RSA-PSS", saltLength: 20 }, pss.publicKey, pssSig, utf8("hello")), "RSA-PSS SHA-1 with saltLength 20 round-trips")
ok(!(await crypto.subtle.verify({ name: "RSA-PSS", saltLength: 32 }, pss.publicKey, pssSig, utf8("hello"))), "RSA-PSS rejects the wrong salt length")
"#;

const SIGN_VERIFY_JS: &str = r#"
const hmacKey = await crypto.subtle.importKey("raw", utf8("secret-key"), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"])
const mac = await crypto.subtle.sign("HMAC", hmacKey, utf8("message"))
eq(mac.byteLength, 32, "HMAC-SHA256 tag length")
ok(await crypto.subtle.verify("HMAC", hmacKey, mac, utf8("message")), "HMAC verify accepts")
ok(!(await crypto.subtle.verify("HMAC", hmacKey, mac, utf8("tampered"))), "HMAC verify rejects")
const noSign = await crypto.subtle.importKey("raw", utf8("k"), { name: "HMAC", hash: "SHA-256" }, false, ["verify"])
const usageError = await rejection(crypto.subtle.sign("HMAC", noSign, utf8("x")))
ok(usageError instanceof DOMException && usageError.name === "InvalidAccessError", "sign without the usage is InvalidAccessError")

const ecdsa = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])
const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, ecdsa.privateKey, utf8("hello"))
eq(sig.byteLength, 64, "P-256 signature is r||s (64 bytes)")
ok(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, ecdsa.publicKey, sig, utf8("hello")), "ECDSA verify accepts")
ok(!(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, ecdsa.publicKey, sig, utf8("other"))), "ECDSA verify rejects")
eq(ecdsa.privateKey.type, "private", "ECDSA private key type")
eq(ecdsa.privateKey.algorithm.namedCurve, "P-256", "ECDSA algorithm.namedCurve")

const ed = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])
const edSig = await crypto.subtle.sign({ name: "Ed25519" }, ed.privateKey, utf8("msg"))
eq(edSig.byteLength, 64, "Ed25519 signature length")
ok(await crypto.subtle.verify({ name: "Ed25519" }, ed.publicKey, edSig, utf8("msg")), "Ed25519 verify accepts")
ok(!(await crypto.subtle.verify({ name: "Ed25519" }, ed.publicKey, edSig, utf8("nope"))), "Ed25519 verify rejects")
"#;

const AES_GCM_JS: &str = r#"
const key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"])
eq(key.algorithm.length, 256, "AES-GCM key length")
const iv = crypto.getRandomValues(new Uint8Array(12))
const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, utf8("secret data"))
eq(ciphertext.byteLength, 11 + 16, "AES-GCM ciphertext carries a 16-byte tag")
eq(decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, ciphertext)), "secret data", "AES-GCM round-trip")
const withAad = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: utf8("aad") }, key, utf8("x"))
eq(decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: utf8("aad") }, key, withAad)), "x", "AES-GCM with additionalData")
const tampered = ciphertext.slice(0)
new Uint8Array(tampered)[0] ^= 0xff
ok((await rejection(crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, tampered))) instanceof Error, "AES-GCM rejects a tampered tag")
const cbcKey = await crypto.subtle.generateKey({ name: "AES-CBC", length: 192 }, true, ["encrypt", "decrypt"])
eq(cbcKey.algorithm.length, 192, "AES-CBC-192 key generation")
"#;

const AES_MODES_JS: &str = r#"
const cbcKey = await crypto.subtle.generateKey({ name: "AES-CBC", length: 256 }, true, ["encrypt", "decrypt"])
const iv = hexToBytes("000102030405060708090a0b0c0d0e0f")
const message = utf8("the quick brown fox")
const cbcCt = await crypto.subtle.encrypt({ name: "AES-CBC", iv }, cbcKey, message)
eq(cbcCt.byteLength % 16, 0, "AES-CBC ciphertext is block-aligned")
ok(cbcCt.byteLength > message.byteLength, "AES-CBC adds a padding block")
eq(decode(await crypto.subtle.decrypt({ name: "AES-CBC", iv }, cbcKey, cbcCt)), "the quick brown fox", "AES-CBC round-trip")
const rawCbc = await crypto.subtle.importKey("raw", hexToBytes("2b7e151628aed2a6abf7158809cf4f3c"), { name: "AES-CBC" }, false, ["encrypt"])
const block = await crypto.subtle.encrypt({ name: "AES-CBC", iv }, rawCbc, hexToBytes("6bc1bee22e409f96e93d7e117393172a"))
eq(hex(block).slice(0, 32), "7649abac8119b246cee98e9b12e9197d", "AES-CBC first block matches SP800-38A")

const ctrKey = await crypto.subtle.importKey("raw", hexToBytes("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4"), { name: "AES-CTR" }, false, ["encrypt", "decrypt"])
const vector = await crypto.subtle.encrypt({ name: "AES-CTR", counter: hexToBytes("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"), length: 128 }, ctrKey, hexToBytes("6bc1bee22e409f96e93d7e117393172a"))
eq(hex(vector), "601ec313775789a5b7a7f504bbf3d228", "AES-CTR matches SP800-38A F.5.1")
const counter = hexToBytes("00112233445566778899aabbccddeeff")
const plaintext = utf8("stream cipher plaintext")
const ctrCt = await crypto.subtle.encrypt({ name: "AES-CTR", counter, length: 64 }, ctrKey, plaintext)
eq(decode(await crypto.subtle.decrypt({ name: "AES-CTR", counter, length: 64 }, ctrKey, ctrCt)), "stream cipher plaintext", "AES-CTR round-trip with a 64-bit counter")
"#;

const AES_KW_JS: &str = r#"
const kek = await crypto.subtle.importKey("raw", hexToBytes("000102030405060708090a0b0c0d0e0f"), "AES-KW", false, ["wrapKey", "unwrapKey"])
const target = await crypto.subtle.importKey("raw", hexToBytes("00112233445566778899aabbccddeeff"), { name: "HMAC", hash: "SHA-256" }, true, ["sign"])
const wrapped = await crypto.subtle.wrapKey("raw", target, kek, "AES-KW")
eq(hex(wrapped), "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5", "AES-KW matches RFC 3394")
const back = await crypto.subtle.unwrapKey("raw", wrapped, kek, "AES-KW", { name: "HMAC", hash: "SHA-256" }, true, ["sign"])
eq(hex(await crypto.subtle.exportKey("raw", back)), "00112233445566778899aabbccddeeff", "AES-KW unwrap round-trip")
const kek256 = await crypto.subtle.generateKey({ name: "AES-KW", length: 256 }, true, ["wrapKey", "unwrapKey"])
const aes = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt"])
const wrappedJwk = await crypto.subtle.wrapKey("jwk", aes, kek256, "AES-KW")
const backJwk = await crypto.subtle.unwrapKey("jwk", wrappedJwk, kek256, "AES-KW", { name: "AES-GCM", length: 256 }, true, ["encrypt"])
eq(hex(await crypto.subtle.exportKey("raw", backJwk)), hex(await crypto.subtle.exportKey("raw", aes)), "AES-256-KW wraps a jwk-exported key")
const tooShort = await rejection(crypto.subtle.wrapKey("raw", await crypto.subtle.importKey("raw", utf8("tiny"), { name: "HMAC", hash: "SHA-256" }, true, ["sign"]), kek256, "AES-KW"))
ok(tooShort instanceof Error, "AES-KW refuses a key shorter than two blocks")
"#;

const DERIVE_JS: &str = r#"
const hkdfKey = await crypto.subtle.importKey("raw", utf8("input key material"), "HKDF", false, ["deriveBits"])
const bits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: utf8("salt"), info: utf8("info") }, hkdfKey, 256)
eq(bits.byteLength, 32, "HKDF output length")
const again = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: utf8("salt"), info: utf8("info") }, hkdfKey, 256)
eq(hex(bits), hex(again), "HKDF is deterministic")
const other = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: utf8("salt"), info: utf8("other") }, hkdfKey, 256)
ok(hex(bits) !== hex(other), "HKDF info changes the output")

const pbkdf2Key = await crypto.subtle.importKey("raw", utf8("password"), "PBKDF2", false, ["deriveBits"])
const derived = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: utf8("salt"), iterations: 1 }, pbkdf2Key, 256)
eq(hex(derived), "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b", "PBKDF2-HMAC-SHA256 vector")

const derivedKey = await crypto.subtle.deriveKey({ name: "PBKDF2", hash: "SHA-256", salt: utf8("salt"), iterations: 1 }, pbkdf2Key, { name: "AES-GCM", length: 256 }, true, ["encrypt"])
eq(derivedKey.algorithm.length, 256, "deriveKey produces an AES-GCM key")
"#;

const AGREEMENT_JS: &str = r#"
const alice = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits", "deriveKey"])
const bob = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])
const s1 = await crypto.subtle.deriveBits({ name: "ECDH", public: bob.publicKey }, alice.privateKey, 256)
eq(s1.byteLength, 32, "P-256 shared secret length")
eq(hex(s1), hex(await crypto.subtle.deriveBits({ name: "ECDH", public: alice.publicKey }, bob.privateKey, 256)), "ECDH P-256 agreement is symmetric")

const p384a = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-384" }, true, ["deriveBits"])
const p384b = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-384" }, true, ["deriveBits"])
const s3 = await crypto.subtle.deriveBits({ name: "ECDH", public: p384b.publicKey }, p384a.privateKey, 384)
eq(s3.byteLength, 48, "P-384 shared secret length")
eq(hex(s3), hex(await crypto.subtle.deriveBits({ name: "ECDH", public: p384a.publicKey }, p384b.privateKey, 384)), "ECDH P-384 agreement is symmetric")

const derivedKey = await crypto.subtle.deriveKey({ name: "ECDH", public: bob.publicKey }, alice.privateKey, { name: "AES-GCM", length: 256 }, true, ["encrypt"])
eq(derivedKey.algorithm.name, "AES-GCM", "ECDH deriveKey imports an AES key")

const xa = await crypto.subtle.generateKey("X25519", true, ["deriveBits"])
const xb = await crypto.subtle.generateKey("X25519", true, ["deriveBits"])
const x1 = await crypto.subtle.deriveBits({ name: "X25519", public: xb.publicKey }, xa.privateKey, 256)
eq(x1.byteLength, 32, "X25519 shared secret length")
eq(hex(x1), hex(await crypto.subtle.deriveBits({ name: "X25519", public: xa.publicKey }, xb.privateKey, 256)), "X25519 agreement is symmetric")
eq(hex(Deno.core.ops.op_web_x25519_public(hexToBytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"))), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a", "X25519 public key matches RFC 7748")

const xRaw = await crypto.subtle.exportKey("raw", xa.publicKey)
const xSpki = await crypto.subtle.exportKey("spki", xa.publicKey)
const xPub = await crypto.subtle.importKey("spki", xSpki, "X25519", true, [])
eq(hex(await crypto.subtle.exportKey("raw", xPub)), hex(xRaw), "X25519 spki round-trip")
eq((await crypto.subtle.exportKey("jwk", xa.privateKey)).crv, "X25519", "X25519 jwk crv")
"#;

const KEY_FORMATS_JS: &str = r#"
const aes = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"])
const raw = await crypto.subtle.exportKey("raw", aes)
eq(raw.byteLength, 32, "AES-GCM raw export length")
const fromRaw = await crypto.subtle.importKey("raw", raw, { name: "AES-GCM" }, true, aes.usages)
const iv = crypto.getRandomValues(new Uint8Array(12))
const ct = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, aes, utf8("hi"))
eq(decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv }, fromRaw, ct)), "hi", "AES-GCM raw round-trip")
const jwk = await crypto.subtle.exportKey("jwk", aes)
eq(jwk.kty, "oct", "AES-GCM jwk kty")
const fromJwk = await crypto.subtle.importKey("jwk", jwk, { name: "AES-GCM" }, true, aes.usages)
eq(decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv }, fromJwk, ct)), "hi", "AES-GCM jwk round-trip")
const opaque = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt"])
ok((await rejection(crypto.subtle.exportKey("raw", opaque))) instanceof DOMException, "non-extractable export is refused")

const hmac = await crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-512" }, true, ["sign", "verify"])
const hmacJwk = await crypto.subtle.exportKey("jwk", hmac)
const hmacBack = await crypto.subtle.importKey("jwk", hmacJwk, { name: "HMAC", hash: "SHA-512" }, true, ["sign", "verify"])
eq(hex(await crypto.subtle.sign("HMAC", hmac, utf8("m"))), hex(await crypto.subtle.sign("HMAC", hmacBack, utf8("m"))), "HMAC jwk round-trip")

const ecdsa = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])
const pkcs8 = await crypto.subtle.exportKey("pkcs8", ecdsa.privateKey)
const spki = await crypto.subtle.exportKey("spki", ecdsa.publicKey)
const ecJwk = await crypto.subtle.exportKey("jwk", ecdsa.privateKey)
eq(ecJwk.kty, "EC", "EC jwk kty")
eq(ecJwk.crv, "P-256", "EC jwk curve")
ok(typeof ecJwk.d === "string" && typeof ecJwk.x === "string", "EC jwk carries d and x")
const priv = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "ECDSA", namedCurve: "P-256" }, true, ["sign"])
const pub = await crypto.subtle.importKey("spki", spki, { name: "ECDSA", namedCurve: "P-256" }, true, ["verify"])
const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, priv, utf8("data"))
ok(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, sig, utf8("data")), "ECDSA pkcs8/spki round-trip")
const jwkPriv = await crypto.subtle.importKey("jwk", ecJwk, { name: "ECDSA", namedCurve: "P-256" }, true, ["sign"])
const jwkSig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, jwkPriv, utf8("data"))
ok(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, jwkSig, utf8("data")), "ECDSA jwk private round-trip")
eq((await crypto.subtle.exportKey("raw", ecdsa.publicKey)).byteLength, 65, "P-256 uncompressed public point length")

const ed = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])
const edRaw = await crypto.subtle.exportKey("raw", ed.publicKey)
eq(edRaw.byteLength, 32, "Ed25519 raw public length")
const edJwk = await crypto.subtle.exportKey("jwk", ed.privateKey)
eq(edJwk.crv, "Ed25519", "Ed25519 jwk crv")
const edPub = await crypto.subtle.importKey("raw", edRaw, { name: "Ed25519" }, true, ["verify"])
const edPriv = await crypto.subtle.importKey("jwk", edJwk, { name: "Ed25519" }, true, ["sign"])
ok(await crypto.subtle.verify({ name: "Ed25519" }, edPub, await crypto.subtle.sign({ name: "Ed25519" }, edPriv, utf8("m")), utf8("m")), "Ed25519 raw/jwk round-trip")
"#;
