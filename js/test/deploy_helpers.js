// Shared fixtures for the deploy lifecycle smoke tests.
import { createPlacement } from '../rt/deploy/placement.js'

export const the_error = (error) => error
export const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

export const auth_request = (method, url, token = 'secret') => ({
  method,
  url,
  headers: { get: (name) => (name.toLowerCase() === 'authorization' ? 'Bearer ' + token : null) },
})

export const fake_apps = (overrides = {}) => ({
  list: () => [],
  push: () => Promise.resolve(),
  remove: () => Promise.resolve(),
  ...overrides,
})

export const OTHER_NODE_HOSTS = ['x.example', 'y.example', 'z.example', 'w.example', 'v.example']

export const other_node_host = (placement) =>
  OTHER_NODE_HOSTS.find((candidate) => placement.resolve(candidate) !== 'node-a')

export const placed_nodes = () =>
  createPlacement({
    nodes: [
      { id: 'node-a', url: 'http://node-a:9000' },
      { id: 'node-b', url: 'http://node-b:9000/' },
    ],
    self: 'node-a',
  })
