use super::support::run_bounded;

/// RSA: sign/verify (imported RFC-7517 JWK), generation, OAEP encrypt/decrypt and
/// every key format. `ring` cannot generate RSA or do OAEP; the `rsa` crate does.
#[test]
fn crypto_rsa_round_trips() {
    let body = format!("{}{}", RSA_JWK, RSA_JS);
    run_bounded("web-rsa", &body);
}

const RSA_JWK: &str = include_str!("rsa_jwk.js");

const RSA_JS: &str = r#"
const params = { name: "RSASSA-PKCS1-V1_5", hash: "SHA-256" }
const privateKey = await crypto.subtle.importKey("jwk", rsaJwk, params, true, ["sign"])
const publicKey = await crypto.subtle.importKey("jwk", rsaJwk, params, true, ["verify"])
const signature = await crypto.subtle.sign(params, privateKey, utf8("rsa message"))
eq(signature.byteLength, 256, "RSA-2048 signature length")
ok(await crypto.subtle.verify(params, publicKey, signature, utf8("rsa message")), "RSA PKCS1 verify accepts")
ok(!(await crypto.subtle.verify(params, publicKey, signature, utf8("other"))), "RSA PKCS1 verify rejects")

const spki = await crypto.subtle.exportKey("spki", publicKey)
const publicKey2 = await crypto.subtle.importKey("spki", spki, params, true, ["verify"])
ok(await crypto.subtle.verify(params, publicKey2, signature, utf8("rsa message")), "RSA spki round-trip")

const pkcs8 = await crypto.subtle.exportKey("pkcs8", privateKey)
const privateKey2 = await crypto.subtle.importKey("pkcs8", pkcs8, params, true, ["sign"])
const signature2 = await crypto.subtle.sign(params, privateKey2, utf8("rsa message"))
ok(await crypto.subtle.verify(params, publicKey, signature2, utf8("rsa message")), "RSA pkcs8 round-trip")
eq((await crypto.subtle.exportKey("jwk", privateKey)).kty, "RSA", "RSA jwk export kty")

const pss = { name: "RSA-PSS", hash: "SHA-256" }
const pssSignature = await crypto.subtle.sign(pss, await crypto.subtle.importKey("jwk", rsaJwk, pss, true, ["sign"]), utf8("pss"))
ok(await crypto.subtle.verify(pss, await crypto.subtle.importKey("jwk", rsaJwk, pss, true, ["verify"]), pssSignature, utf8("pss")), "RSA-PSS round-trip")

const oaepParams = { name: "RSA-OAEP", hash: "SHA-256", modulusLength: 2048, publicExponent: Uint8Array.of(1, 0, 1) }
const oaep = await crypto.subtle.generateKey(oaepParams, true, ["encrypt", "decrypt"])
eq(oaep.privateKey.algorithm.modulusLength, 2048, "RSA-OAEP modulusLength")
const ciphertext = await crypto.subtle.encrypt({ name: "RSA-OAEP" }, oaep.publicKey, utf8("secret message"))
eq(ciphertext.byteLength, 256, "RSA-2048 OAEP ciphertext length")
eq(decode(await crypto.subtle.decrypt({ name: "RSA-OAEP" }, oaep.privateKey, ciphertext)), "secret message", "RSA-OAEP round-trip")

const oaepSpki = await crypto.subtle.exportKey("spki", oaep.publicKey)
const oaepPub = await crypto.subtle.importKey("spki", oaepSpki, { name: "RSA-OAEP", hash: "SHA-256" }, true, ["encrypt"])
const ciphertext2 = await crypto.subtle.encrypt({ name: "RSA-OAEP" }, oaepPub, utf8("again"))
eq(decode(await crypto.subtle.decrypt({ name: "RSA-OAEP" }, oaep.privateKey, ciphertext2)), "again", "RSA-OAEP spki round-trip")

const oaepPkcs8 = await crypto.subtle.exportKey("pkcs8", oaep.privateKey)
const oaepPriv = await crypto.subtle.importKey("pkcs8", oaepPkcs8, { name: "RSA-OAEP", hash: "SHA-256" }, true, ["decrypt"])
eq(decode(await crypto.subtle.decrypt({ name: "RSA-OAEP" }, oaepPriv, ciphertext)), "secret message", "RSA-OAEP pkcs8 round-trip")
eq((await crypto.subtle.exportKey("jwk", oaep.publicKey)).kty, "RSA", "RSA-OAEP jwk export")

const generated = await crypto.subtle.generateKey({ name: "RSASSA-PKCS1-v1_5", hash: "SHA-256", modulusLength: 2048, publicExponent: Uint8Array.of(1, 0, 1) }, true, ["sign", "verify"])
const generatedSig = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", generated.privateKey, utf8("generated"))
ok(await crypto.subtle.verify("RSASSA-PKCS1-v1_5", generated.publicKey, generatedSig, utf8("generated")), "generated RSA key signs and verifies")
"#;
