import { readFile } from './io.js'
import { configDir, configFile, stateDir } from './paths.js'

const as_empty = () => ({})
const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return {}
  }
}

export const loadConfig = () => readFile(configFile(), { encoding: 'utf8' }).then(parse).catch(as_empty)

const walk = (value, path) => path.reduce((node, key) => (node == null ? undefined : node[key]), value)

export const configValue = async (path = [], fallback = undefined) =>
  walk(await loadConfig(), path) ?? fallback

export const appSection = async (name) => (await loadConfig())[name] ?? {}

export { configDir, configFile, stateDir }
