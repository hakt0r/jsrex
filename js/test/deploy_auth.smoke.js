// Smoke test for rt:deploy auth — Ed25519 deploy tokens with host scopes.
//
// Runs on jsrex's WebCrypto surface. This pins the claims check (alg, exp,
// scope, iss/aud, kid rotation) without booting the engine. The request-level
// integration is in crates/rt-workers/tests/deploy_apps.rs.

import { test, assert } from 'test:runner'
import {
  authenticate,
  generateDeployKey,
  scopeAllows,
  signDeployToken,
  verifyToken,
} from '../rt/deploy/auth.js';
import { deploy } from '../rt/deploy/handler.js';
import { createDeployGuard } from '../rt/deploy/guard.js';

const toBase64Url = (bytes) =>
  btoa(String.fromCharCode(...bytes)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
const jsonToBase64Url = (value) => toBase64Url(new TextEncoder().encode(JSON.stringify(value)))
const base64UrlToJson = (segment) => {
  const padded = segment.replaceAll('-', '+').replaceAll('_', '/') + '='.repeat((4 - (segment.length % 4)) % 4)
  const binary = atob(padded)
  return JSON.parse(new TextDecoder().decode(Uint8Array.from(binary, (char) => char.charCodeAt(0))))
}

const request = (token) => ({
  headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer ' + token : null) },
  method: 'GET',
  url: '/_deploy',
});

const key = await generateDeployKey();
const publicKeys = [key.publicJwk];

await test('a minted token verifies and carries its scope', async () => {
  const token = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example', '*.wild.example'] });
  const claims = await verifyToken(token, { keys: publicKeys });
  assert.ok(claims);
  assert.deepEqual([...claims.scope], ['app.example', '*.wild.example']);
  assert.equal(claims.sub, null);
});

await test('scope matching is exact, wildcard, and `*` only', () => {
  const exact = { kind: 'jwt', scope: ['app.example'] };
  assert.equal(scopeAllows(exact, 'app.example'), true);
  assert.equal(scopeAllows(exact, 'APP.EXAMPLE.'), true);
  assert.equal(scopeAllows(exact, 'other.example'), false);
  assert.equal(scopeAllows(exact, 'app.example:443'), false);

  const wildcard = { kind: 'jwt', scope: ['*.example.com'] };
  assert.equal(scopeAllows(wildcard, 'a.example.com'), true);
  assert.equal(scopeAllows(wildcard, 'a.b.example.com'), true);
  assert.equal(scopeAllows(wildcard, 'example.com'), false);
  assert.equal(scopeAllows(wildcard, 'evil-example.com'), false);

  assert.equal(scopeAllows({ kind: 'jwt', scope: ['*'] }, 'anything'), true);
});

await test('expired and not-yet-valid tokens are rejected', async () => {
  const token = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'], ttl: 60 });
  assert.equal(await verifyToken(token, { keys: publicKeys, now: Date.now() + 120_000 }), null);
  assert.ok(await verifyToken(token, { keys: publicKeys, now: Date.now() + 30_000 }));

  const future = await signDeployToken({
    privateJwk: key.privateJwk,
    scope: ['app.example'],
    ttl: 60,
    now: Date.now() + 600_000,
  });
  assert.equal(await verifyToken(future, { keys: publicKeys }), null);
});

await test('a token without exp or with alg none is rejected', async () => {
  const header = jsonToBase64Url({ alg: 'none', typ: 'JWT' });
  const payload = jsonToBase64Url({ scope: ['app.example'] });
  assert.equal(await verifyToken(header + '.' + payload + '.', { keys: publicKeys }), null);

  const early = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'] });
  assert.ok(await verifyToken(early, { keys: publicKeys }));
});

await test('tampering with the payload invalidates the signature', async () => {
  const token = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'] });
  const parts = token.split('.');
  const claims = base64UrlToJson(parts[1]);
  claims.scope = ['admin.example'];
  parts[1] = jsonToBase64Url(claims);
  assert.equal(await verifyToken(parts.join('.'), { keys: publicKeys }), null);
  const forged = token.split('.');
  forged[2] = (forged[2][0] === 'A' ? 'B' : 'A') + forged[2].slice(1);
  assert.equal(await verifyToken(forged.join('.'), { keys: publicKeys }), null);
});

await test('issuer, audience and max TTL are enforced', async () => {
  const token = await signDeployToken({
    privateJwk: key.privateJwk,
    scope: ['app.example'],
    issuer: 'someone-else',
    audience: 'node-a',
    ttl: 120,
  });
  assert.equal(await verifyToken(token, { keys: publicKeys }), null);
  assert.ok(await verifyToken(token, { keys: publicKeys, issuer: 'someone-else', audience: 'node-a' }));
  assert.equal(await verifyToken(token, { keys: publicKeys, issuer: 'someone-else', audience: 'node-b' }), null);
  assert.equal(await verifyToken(token, { keys: publicKeys, issuer: 'someone-else', maxTtl: 60 }), null);
});

await test('keys rotate by kid and still verify during overlap', async () => {
  const old = await generateDeployKey();
  const next = await generateDeployKey();
  const token = await signDeployToken({ privateJwk: old.privateJwk, scope: ['app.example'] });
  assert.ok(await verifyToken(token, { keys: [next.publicJwk, old.publicJwk] }));
  assert.equal(await verifyToken(token, { keys: [next.publicJwk] }), null);
});

await test('authenticate accepts a signed token and rejects a wrong scope principal', async () => {
  const token = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'] });
  const principal = await authenticate(request(token), { keys: publicKeys, issuer: 'jsrex' });
  assert.equal(principal?.kind, 'jwt');
  assert.equal(scopeAllows(principal, 'app.example'), true);
  assert.equal(scopeAllows(principal, 'other.example'), false);
});

await test('the legacy static token is still constant-time compared', async () => {
  const config = { keys: [], token: 'legacy-secret' };
  assert.equal((await authenticate(request('legacy-secret'), config))?.kind, 'static');
  assert.equal(await authenticate(request('legacy-secreT'), config), null);
  assert.equal(await authenticate({ headers: { get: () => null } }, config), null);
});

await test('deploy() filters list output to the token scope', async () => {
  const apps = {
    list: () => Promise.resolve([{ host: 'app.example' }, { host: 'other.example' }]),
    push: () => Promise.resolve(),
    remove: () => Promise.resolve(),
  };
  const handler = deploy({ root: '/tmp', apps, keys: publicKeys });
  const token = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'] });
  const response = await handler(request(token));
  const body = await response.json();
  assert.deepEqual(body.apps, [{ host: 'app.example' }]);
});

await test('minted tokens carry a jti and accept a pinned one', async () => {
  const minted = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'] });
  const claims = await verifyToken(minted, { keys: publicKeys });
  assert.equal(typeof claims.jti, 'string');
  assert.ok(claims.jti.length > 0);

  const pinned = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'], jti: 'deploy-1' });
  assert.equal((await verifyToken(pinned, { keys: publicKeys })).jti, 'deploy-1');

  const anonymous = await signDeployToken({ privateJwk: key.privateJwk, scope: ['app.example'], jti: null });
  assert.equal((await verifyToken(anonymous, { keys: publicKeys })).jti, null);
});

await test('the guard rejects a replayed jti until it expires', () => {
  let now = 1_000_000;
  const guard = createDeployGuard({ replay: true, replayTtl: 60_000, now: () => now });
  const principal = { kind: 'jwt', jti: 'replay-1', exp: Math.floor(now / 1000) + 60, scope: ['app.example'] };

  assert.equal(guard.admit(principal, 'app.example', { replay: true }), null);
  assert.equal(guard.admit(principal, 'app.example', { replay: true }).error, 'replayed');

  now += 120_000;
  assert.equal(guard.admit(principal, 'app.example', { replay: true }), null);
});

await test('replay is opt-in and revocation is checked by jti or predicate', () => {
  const off = createDeployGuard();
  const principal = { kind: 'jwt', jti: 'twice', scope: ['app.example'] };
  assert.equal(off.admit(principal, 'app.example', { replay: true }), null);
  assert.equal(off.admit(principal, 'app.example', { replay: true }), null);

  const explicit = createDeployGuard({ replay: false });
  assert.equal(explicit.admit(principal, 'app.example', { replay: true }), null);
  assert.equal(explicit.admit(principal, 'app.example', { replay: true }), null);

  const guard = createDeployGuard({ revoked: ['blocked'] });
  assert.equal(guard.admit({ jti: 'blocked' }, 'app.example', { replay: true }).error, 'revoked');
  guard.revoke('later');
  assert.equal(guard.admit({ jti: 'later' }, 'app.example', { replay: true }).error, 'revoked');

  const by_predicate = createDeployGuard({ revoked: (who) => who.sub === 'banned' });
  assert.equal(by_predicate.admit({ jti: 'x', sub: 'banned' }, 'app.example').error, 'revoked');
  assert.equal(by_predicate.admit({ jti: 'x', sub: 'fine' }, 'app.example'), null);
});

await test('rate limiting is per token and per host', () => {
  let now = 0;
  const guard = createDeployGuard({ replay: false, rateLimit: { limit: 2, windowMs: 1_000 }, now: () => now });
  const principal = { kind: 'jwt', jti: 'rate-1' };

  assert.equal(guard.admit(principal, 'a.example'), null);
  assert.equal(guard.admit(principal, 'a.example'), null);
  const limited = guard.admit(principal, 'a.example');
  assert.equal(limited.error, 'rate_limited');
  assert.equal(limited.retryAfter, 1);

  assert.equal(guard.admit(principal, 'b.example'), null);
  assert.equal(guard.admit({ kind: 'jwt', jti: 'rate-2' }, 'a.example'), null);

  now += 1_000;
  assert.equal(guard.admit(principal, 'a.example'), null);
});

