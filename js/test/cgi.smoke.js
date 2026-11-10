import { Request, cgiHandler } from 'rt:std'

const the_error = (error) => error
const SCRIPT = 'printf "Status: 201 Created\\r\\nContent-Type: text/plain\\r\\nX-Method: %s\\r\\nX-Path: %s\\r\\nX-Query: %s\\r\\n\\r\\n" "$REQUEST_METHOD" "$PATH_INFO" "$QUERY_STRING"; cat'

const handler = cgiHandler({ binary: '/bin/sh', args: ['-c', SCRIPT] })
const request = new Request('https://cgi.test/echo?x=1', {
  method: 'POST',
  headers: { 'content-type': 'text/plain' },
  body: 'ping',
})

const response = await handler(request)
const body = await response.text()
if (response.status !== 201) throw new Error(`status: ${response.status}`)
if (response.headers.get('x-method') !== 'POST') throw new Error('REQUEST_METHOD')
if (response.headers.get('x-path') !== '/echo') throw new Error('PATH_INFO')
if (response.headers.get('x-query') !== 'x=1') throw new Error('QUERY_STRING')
if (body !== 'ping') throw new Error(`body: ${JSON.stringify(body)}`)

const early = cgiHandler({
  binary: '/bin/sh',
  args: ['-c', 'exit 1'],
  before: ({ url }) => (url.pathname === '/missing' ? new Response('nope', { status: 404 }) : undefined),
})
const missing = await early(new Request('https://cgi.test/missing', { method: 'GET' }))
if (missing.status !== 404 || (await missing.text()) !== 'nope') throw new Error('before short-circuit')

const broken = cgiHandler({ binary: '/bin/sh', args: ['-c', 'printf "no headers"; exit 3'] })
const failed = await broken(new Request('https://cgi.test/broken', { method: 'GET' })).catch(the_error)
if (failed instanceof Error) throw failed
if (failed.status !== 502) throw new Error(`broken: ${failed.status}`)

console.log('cgi smoke ok')
