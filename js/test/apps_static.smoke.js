import { afterAll, assert, test } from 'test:runner'
import { mkdir, readFile, remove, writeFile } from '../rt/io.js'
import { staticHandler } from '../rt/apps/static.js'

const dir = `/tmp/jsrex-static-${Date.now()}-${Math.floor(Math.random() * 1e6)}`
const CONTENT = '0123456789'
const decoder = new TextDecoder()
const the_error = (error) => error

await mkdir(dir)
await writeFile(`${dir}/asset.bin`, CONTENT)
await writeFile(`${dir}/empty.txt`, '')
const serve = staticHandler(dir)

afterAll(() => remove(dir, { recursive: true }).catch(the_error))

const request = (path, headers = {}, method = 'GET') =>
  new Request(`http://static.local${path}`, { method, headers })

const body_text = async (response) => {
  if (response.bodyFile !== null) return decoder.decode(await readFile(response.bodyFile))
  return response.text()
}

test('full responses advertise byte ranges and keep the content type', async () => {
  const response = await serve(request('/asset.bin'))
  assert.equal(response.status, 200)
  assert.equal(response.headers.get('accept-ranges'), 'bytes')
  assert.equal(response.headers.get('content-type'), 'application/octet-stream')
  assert.equal(await body_text(response), CONTENT)
})

test('an explicit byte range returns 206 with content-range and the slice', async () => {
  const response = await serve(request('/asset.bin', { Range: 'bytes=2-5' }))
  assert.equal(response.status, 206)
  assert.equal(response.headers.get('content-range'), 'bytes 2-5/10')
  assert.equal(response.headers.get('content-length'), '4')
  assert.equal(response.headers.get('accept-ranges'), 'bytes')
  assert.equal(response.headers.get('content-type'), 'application/octet-stream')
  assert.equal(await response.text(), '2345')
})

test('open-ended, suffix and clamped ranges resolve against the file size', async () => {
  const cases = [
    ['bytes=7-', '789', 'bytes 7-9/10'],
    ['bytes=-3', '789', 'bytes 7-9/10'],
    ['bytes=5-99', '56789', 'bytes 5-9/10'],
    ['bytes=0-0', '0', 'bytes 0-0/10'],
  ]
  for (const [header, body, content_range] of cases) {
    const response = await serve(request('/asset.bin', { Range: header }))
    assert.equal(response.status, 206, header)
    assert.equal(response.headers.get('content-range'), content_range, header)
    assert.equal(await response.text(), body, header)
  }
})

test('unsatisfiable ranges return 416 with the full size and no body', async () => {
  for (const header of ['bytes=10-', 'bytes=-0', 'bytes=99-100']) {
    const response = await serve(request('/asset.bin', { Range: header }))
    assert.equal(response.status, 416, header)
    assert.equal(response.headers.get('content-range'), 'bytes */10', header)
    assert.equal(response.headers.get('accept-ranges'), 'bytes', header)
    assert.equal(await response.text(), '', header)
  }
  const empty = await serve(request('/empty.txt', { Range: 'bytes=0-0' }))
  assert.equal(empty.status, 416)
  assert.equal(empty.headers.get('content-range'), 'bytes */0')
})

test('malformed or multi-part ranges are ignored and the full file is served', async () => {
  for (const header of ['bytes=abc', 'bytes=0-1,3-4', 'bytes=5-2', 'items=0-1']) {
    const response = await serve(request('/asset.bin', { Range: header }))
    assert.equal(response.status, 200, header)
    assert.equal(response.headers.get('content-range'), null, header)
    assert.equal(await body_text(response), CONTENT, header)
  }
})

test('HEAD carries the range headers and the length without a body', async () => {
  const head = await serve(request('/asset.bin', {}, 'HEAD'))
  assert.equal(head.status, 200)
  assert.equal(head.headers.get('accept-ranges'), 'bytes')
  assert.equal(head.headers.get('content-length'), '10')
  assert.equal(await head.text(), '')

  const ranged = await serve(request('/asset.bin', { Range: 'bytes=2-5' }, 'HEAD'))
  assert.equal(ranged.status, 206)
  assert.equal(ranged.headers.get('content-range'), 'bytes 2-5/10')
  assert.equal(ranged.headers.get('content-length'), '4')
  assert.equal(await ranged.text(), '')
})
