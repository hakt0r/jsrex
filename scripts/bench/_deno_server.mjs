const PORT = Number(Deno.env.get('PORT') ?? 18443)
const CERT = Deno.env.get('CERT') ?? ''
const KEY = Deno.env.get('KEY') ?? ''
const MODE = Deno.env.get('MODE') ?? 'hello'
const FILE = Deno.env.get('FILE') ?? ''
const BODY = 'x'.repeat(12)

const cert = Deno.readTextFileSync(CERT)
const key = Deno.readTextFileSync(KEY)
const cached = MODE === 'file' ? Deno.readFileSync(FILE) : null

Deno.serve(
  {
    hostname: '127.0.0.1',
    port: PORT,
    reusePort: Deno.env.get('REUSEPORT') === '1',
    cert,
    key,
    onListen: ({ port }) => console.log('listening:' + port),
  },
  async (request) => {
    if (MODE === 'file') {
      return new Response(cached, { headers: { 'content-type': 'application/octet-stream' } })
    }
    if (MODE === 'echo') {
      await request.arrayBuffer()
      return new Response('ok')
    }
    return new Response(BODY, { headers: { 'content-type': 'text/plain' } })
  },
)
