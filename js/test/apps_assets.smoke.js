// Smoke test for the browser asset/JSX handler (rt:apps assetHandler).

import { afterAll, test, assert } from 'test:runner'
import { mkdir, remove, writeFile } from '../rt/io.js'
import { assetHandler } from '../rt/apps/assets.js'

const join = (...parts) => parts.join('/').replace(/\/+/g, '/')
const dir = join('/tmp', `jsrex-assets-${Date.now()}-${Math.floor(Math.random() * 1e6)}`)
const public_dir = join(dir, 'public')
const shared_dir = join(dir, '_shared/client')

await mkdir(public_dir)
await mkdir(join(dir, '_shared/registry'))
await mkdir(join(shared_dir, 'preact'))

const write = (path, text) => writeFile(path, text)

await write(join(public_dir, 'index.html'), '<h1>home</h1>')
await write(join(public_dir, 'app.jsx'), 'export const App = () => <div>hi</div>\n')
await write(join(public_dir, 'data.txt'), 'static text')
await write(join(shared_dir, 'view.jsx'), 'export const View = () => <span>view</span>\n')
await write(join(dir, '_shared/registry/menu.js'), 'export const menu = true\n')
await write(join(dir, '_shared/tailwind.css'), 'body { color: red }\n')
await write(join(dir, 'special.txt'), 'special')
await write(join(dir, 'root.txt'), 'root fallback')

const request = (path) => new Request(`http://app.local${path}`)
const output = async (response) => ({
  status: response.status,
  type: response.headers.get('content-type'),
  text: await response.text(),
})

const assets = assetHandler({
  root: public_dir,
  shared: shared_dir,
  base: dir,
  files: { '/special.txt': { path: join(dir, 'special.txt'), headers: { 'content-type': 'text/plain' } } },
  fallback: (req, path) => (path === '/root.txt' ? new Response('from root') : null),
  noStore: true,
})

afterAll(() => remove(dir, { recursive: true }).catch(() => {}))

test('static files keep their content type', async () => {
  const page = await output(await assets(request('/index.html')))
  assert.equal(page.status, 200)
  assert.equal(page.type, 'text/html; charset=utf-8')
})

test('jsx under root and under /_shared is transformed for /preact', async () => {
  const local = await output(await assets(request('/app.jsx')))
  const shared = await output(await assets(request('/_shared/client/view.jsx')))
  for (const module of [local, shared]) {
    assert.equal(module.status, 200)
    assert.equal(module.type, 'text/javascript; charset=utf-8')
    assert.ok(module.text.includes('/preact/jsx-runtime'), 'uses the automatic runtime')
    assert.ok(!module.text.includes('<div>') && !module.text.includes('<span>'), 'jsx syntax is gone')
  }
})

test('the shared layout and file overrides are served', async () => {
  const menu = await output(await assets(request('/menu.js')))
  const tailwind = await output(await assets(request('/tailwind.css')))
  const special = await output(await assets(request('/special.txt')))
  assert.equal(menu.status, 200)
  assert.equal(menu.type, 'text/javascript; charset=utf-8')
  assert.equal(tailwind.status, 200)
  assert.equal(tailwind.type, 'text/css; charset=utf-8')
  assert.equal(special.status, 200)
  assert.equal(special.type, 'text/plain')
})

test('the fallback handles other roots and noStore is applied', async () => {
  const root = await output(await assets(request('/root.txt')))
  const missing = await output(await assets(request('/missing.txt')))
  assert.equal(root.status, 200)
  assert.equal(root.text, 'from root')
  assert.equal((await assets(request('/root.txt'))).headers.get('cache-control'), 'no-store')
  assert.equal(missing.status, 404)
})
