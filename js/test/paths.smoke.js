import { test, assert } from 'test:runner'
import { configDir, configFile, stateDir, stateChild } from '../rt/paths.js'

const lookup = (env) => (key) => env[key]

await test('the explicit roots win', () => {
  const env = lookup({
    JSREX_CONFIG_DIR: '/conf',
    JSREX_STATE_DIR: '/state',
    XDG_CONFIG_HOME: '/xdg',
    XDG_STATE_HOME: '/xdg-state',
    HOME: '/home/me',
  })
  assert.equal(configDir(env), '/conf')
  assert.equal(stateDir(env), '/state')
})

await test('xdg comes before home', () => {
  const env = lookup({ XDG_CONFIG_HOME: '/xdg', XDG_STATE_HOME: '/xdg-state', HOME: '/home/me' })
  assert.equal(configDir(env), '/xdg/jsrex')
  assert.equal(stateDir(env), '/xdg-state/jsrex')
})

await test('a user without xdg uses home', () => {
  const env = lookup({ HOME: '/home/me' })
  assert.equal(configDir(env), '/home/me/.config/jsrex')
  assert.equal(stateDir(env), '/home/me/.local/state/jsrex')
})

await test('a process without home uses etc and var lib', () => {
  const env = lookup({})
  assert.equal(configDir(env), '/etc/jsrex')
  assert.equal(stateDir(env), '/var/lib/jsrex')
})

await test('files and children hang off the roots', () => {
  const env = lookup({ JSREX_CONFIG_DIR: '/conf', JSREX_STATE_DIR: '/state' })
  assert.equal(configFile(env), '/conf/config.json')
  assert.equal(stateChild('storage', env), '/state/storage')
})
