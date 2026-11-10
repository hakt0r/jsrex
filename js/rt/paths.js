import { env } from './io.js'

const APP = 'jsrex'
const SYSTEM_CONFIG = '/etc/jsrex'
const SYSTEM_STATE = '/var/lib/jsrex'

const present = (value) => (value == null || value === '' ? null : value)
const default_lookup = (key) => env(key)

const dirs_of = (lookup) => {
  const home = present(lookup('HOME'))
  const xdg_config = present(lookup('XDG_CONFIG_HOME'))
  const xdg_state = present(lookup('XDG_STATE_HOME'))
  const config =
    present(lookup('JSREX_CONFIG_DIR')) ??
    (xdg_config ? `${xdg_config}/${APP}` : null) ??
    (home ? `${home}/.config/${APP}` : SYSTEM_CONFIG)
  const state =
    present(lookup('JSREX_STATE_DIR')) ??
    (xdg_state ? `${xdg_state}/${APP}` : null) ??
    (home ? `${home}/.local/state/${APP}` : SYSTEM_STATE)
  return { config, state }
}

export const configDir = (lookup = default_lookup) => dirs_of(lookup).config

export const stateDir = (lookup = default_lookup) => dirs_of(lookup).state

export const configFile = (lookup = default_lookup) => `${configDir(lookup)}/config.json`

export const stateChild = (name, lookup = default_lookup) => `${stateDir(lookup)}/${name}`
