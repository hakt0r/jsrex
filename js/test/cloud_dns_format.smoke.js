import { test, assert } from 'test:runner'
import { readFile } from 'rt:io'
import { parse } from '../rt/cloud/derive/parse.js'
import { emit } from '../rt/cloud/derive/format.js'

const fixture = new URL('./fixtures/cloud/dns-prod-seq42.data', import.meta.url)
const live = (await readFile(fixture.pathname, { encoding: 'utf8' })).replace(/\r\n/g, '\n')


await test('the live zone round-trips byte-for-byte', () => {
  assert.equal(emit(parse(live)), live)
})

await test('the fixture parses into five zones', () => {
  const { headTtl, zones } = parse(live)
  assert.equal(headTtl, 300)
  assert.deepEqual(zones.map((zone) => zone.apex), ['apricot.example', 'hazel.example', 'indigo.example', 'koala.example', 'lemon.example'])
})

await test('TXT spaces and colons are emitted as octal escapes', () => {
  const value = 'v=spf1 mx -all rua=mailto:spam@hazel.example'
  const text = emit({ headTtl: 300, zones: [{ apex: 'hazel.example', records: [{ type: 'TXT', owner: 'hazel.example', value, ttl: 600 }] }] })
  assert.match(text, /v=spf1\\040mx\\040-all\\040rua=mailto\\072spam@hazel\.example:600/)
})

await test('AAAA expands to 32 lowercase hex characters', () => {
  const text = emit({ headTtl: 300, zones: [{ apex: 'hazel.example', records: [{ type: 'AAAA', owner: 'hazel.example', value: '2001:db8::1', ttl: 43200 }] }] })
  assert.match(text, /^6 hazel\.example:20010db8000000000000000000000001:43200$/m)
})
