import { test, assert } from 'test:runner'
import { parseCookies, serializeCookie } from 'rt:http'
import { parseCookies as stdParseCookies, serializeCookie as stdSerializeCookie } from 'rt:std'

test('parses several cookies', () => {
  assert.deepEqual(parseCookies('a=1; b=two; c=three'), { a: '1', b: 'two', c: 'three' })
})

test('unquotes values and keeps escapes', () => {
  assert.deepEqual(parseCookies('quoted="hello world"; escaped="a\\"b"; backslash="a\\\\b"'), {
    quoted: 'hello world',
    escaped: 'a"b',
    backslash: 'a\\b',
  })
})

test('skips empty and malformed parts', () => {
  assert.deepEqual(parseCookies(';; a=1; ; novalue; =x; b=2;'), { a: '1', b: '2' })
  assert.deepEqual(parseCookies(''), {})
  assert.deepEqual(parseCookies(null), {})
})

test('serializes quoted values', () => {
  assert.equal(serializeCookie('a', 'hello world'), 'a="hello world"')
  assert.equal(serializeCookie('a', 'simple'), 'a=simple')
})

test('serializes SameSite and flags', () => {
  assert.equal(
    serializeCookie('sid', 'abc', { path: '/', httpOnly: true, secure: true, sameSite: 'lax' }),
    'sid=abc; Path=/; HttpOnly; Secure; SameSite=Lax',
  )
  assert.equal(serializeCookie('sid', 'abc', { sameSite: 'NONE' }), 'sid=abc; SameSite=None')
})

test('serializes Max-Age, Domain and Expires', () => {
  assert.equal(
    serializeCookie('sid', 'abc', { domain: 'example.com', maxAge: 3600, expires: new Date('2026-01-01T00:00:00Z') }),
    'sid=abc; Domain=example.com; Max-Age=3600; Expires=Thu, 01 Jan 2026 00:00:00 GMT',
  )
})

test('returns values for malformed input', () => {
  assert.equal(serializeCookie('', 'x'), '')
  assert.equal(serializeCookie('bad name', 'x'), '')
  assert.equal(serializeCookie('a', 'x', { sameSite: 'sometimes' }), 'a=x')
})

test('rt:std re-exports the cookie helpers', () => {
  assert.equal(stdParseCookies, parseCookies)
  assert.equal(stdSerializeCookie, serializeCookie)
})
