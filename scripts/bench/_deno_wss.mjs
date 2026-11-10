const PORT = Number(Deno.env.get('PORT') ?? 18444)
const CERT = Deno.env.get('CERT') ?? ''
const KEY = Deno.env.get('KEY') ?? ''

const cert = Deno.readTextFileSync(CERT)
const key = Deno.readTextFileSync(KEY)

Deno.serve(
  {
    hostname: '127.0.0.1',
    port: PORT,
    reusePort: Deno.env.get('REUSEPORT') === '1',
    cert,
    key,
    onListen: ({ port }) => console.log('listening:' + port),
  },
  (request) => {
    const { socket, response } = Deno.upgradeWebSocket(request)
    socket.onmessage = (event) => socket.send(event.data)
    return response
  },
)
