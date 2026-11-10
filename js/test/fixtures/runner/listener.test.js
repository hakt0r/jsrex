import { assert, afterAll, beforeAll, test } from 'test:runner'

import { Response, serve } from 'rt:std'

let server
let base

const app = () => new Response('pong')

beforeAll(() => {
  server = serve({ host: '127.0.0.1', port: 0 }, app)
  base = `http://127.0.0.1:${server.port}`
})

afterAll(() => server.close())

test('a test can own a real listener', async () => {
  const response = await fetch(`${base}/ping`)
  assert.equal(response.status, 200)
  assert.equal(await response.text(), 'pong')
})
