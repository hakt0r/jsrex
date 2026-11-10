import { mkdir, remove, writeFile } from '../io.js'
import { serve } from '../net.js'
import { Response } from '../net/response.js'

const PREFIX = '/.well-known/acme-challenge/'
const noop = () => {}

const handler = (tokens) => (request) => {
  const path = new URL(request.url, 'http://acme.local').pathname
  if (!path.startsWith(PREFIX)) return Response.text('Not Found', { status: 404 })
  const key = tokens.get(path.slice(PREFIX.length))
  return key == null ? Response.text('Not Found', { status: 404 }) : Response.text(key)
}

const challenge_dir = (root) => `${String(root).replace(/\/+$/, '')}${PREFIX.replace(/\/$/, '')}`

export function challenge_server(tokens, port) {
  const server = serve({ host: '::', port }, handler(tokens))
  return { server, port: server.port, close: () => server.close() }
}

export function webrootProvider(root) {
  const dir = challenge_dir(root)
  return {
    async present({ token, key }) {
      await mkdir(dir)
      await writeFile(`${dir}/${token}`, key)
    },
    async cleanup({ token }) {
      await remove(`${dir}/${token}`).catch(noop)
    },
  }
}
