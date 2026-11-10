import { appSection } from 'rt:std'
import { createControl } from './control.js'
import { loadReplicas, replicaStatus } from './replicas.js'

const CONFIG = await appSection('dns')
const ACME = CONFIG.acme ?? {}

const REPLICAS_FILE = '/etc/jsrex/replicas.json'
const TTL = 60
const WAIT = 15
const RETRIES = 5
const POLL = 500

const the_error = (error) => error

const positive = (value, fallback) => {
  const number = Number(value)
  return Number.isFinite(number) && number > 0 ? number : fallback
}

const settings = () => ({
  ttl: positive(ACME.ttl, TTL),
  wait: positive(ACME.wait, WAIT) * 1000,
  retries: positive(ACME.retries, RETRIES),
  replicas: CONFIG.replicasFile ?? REPLICAS_FILE,
})

const lines_of = (text) => {
  const lines = text.split('\n')
  if (lines[lines.length - 1] === '') lines.pop()
  return lines
}

const apexes_of = (text) =>
  lines_of(text)
    .filter((line) => line.startsWith('. '))
    .map((line) => line.slice(2).split(':')[0].trim())

const apex_of = (text, name) => {
  const matches = apexes_of(text).filter((apex) => name === apex || name.endsWith(`.${apex}`))
  if (matches.length === 0) return null
  return matches.reduce((longest, apex) => (apex.length > longest.length ? apex : longest))
}

const canonical = (text, name) => {
  const seen = new Set([name])
  let current = name
  for (let step = 0; step < 8; step += 1) {
    const apex = apex_of(text, current)
    if (apex === null || current === apex) return current
    const prefix = `C ${current}:`
    const target = lines_of(text).find((line) => line.startsWith(prefix))?.slice(prefix.length).split(':')[0]
    if (target == null || seen.has(target)) return current
    current = target
    seen.add(current)
  }
  return current
}

const record = (name, value, ttl) => `' ${name}:${value}:${ttl}`

const insert = (text, line, name) => {
  const apex = apex_of(text, name)
  const lines = lines_of(text)
  const marker = `. ${apex}:`
  const at = apex === null ? -1 : lines.findIndex((item) => item.startsWith(marker))
  if (at < 0) {
    lines.push(line)
    return `${lines.join('\n')}\n`
  }
  lines.splice(at + 1, 0, line)
  return `${lines.join('\n')}\n`
}

const strip = (text, line) => {
  const lines = lines_of(text).filter((item) => item.trim() !== line.trim())
  return `${lines.join('\n')}\n`
}

const mutate = (entry, ttl) => (text) => {
  const name = canonical(text, entry.record)
  return insert(text, record(name, entry.value, ttl), name)
}

const desired = (entry, ttl) => (text) => {
  const name = canonical(text, entry.record)
  return strip(text, record(name, entry.value, ttl))
}

const read_zone = async (control) => {
  const zone = await control.zone()
  if (zone?.ok !== true) throw new Error(zone?.message ?? 'dnsrex zone read failed')
  return { text: zone.text, seq: zone.seq }
}

const publish = async (control, transform, state, retries) => {
  let text = transform(state.text)
  let seq = state.seq
  if (text === state.text) return { ok: true, seq, changed: false }
  for (let attempt = 0; attempt < retries; attempt += 1) {
    const reply = await control.publish(text, { ifSeq: seq })
    if (reply?.ok === true) return { ...reply, changed: true }
    if (reply?.code !== 'conflict') throw new Error(reply?.message ?? 'dnsrex publish failed')
    const fresh = await read_zone(control)
    seq = fresh.seq
    text = transform(fresh.text)
    if (text === fresh.text) return { ok: true, seq, changed: false }
  }
  throw new Error('dnsrex publish kept conflicting')
}

const as_list = (value) =>
  Array.isArray(value)
    ? value
    : String(value ?? '')
      .split(',')
      .map((item) => item.trim())
      .filter(Boolean)

const replicas_of = async (file) => {
  const listed = as_list(CONFIG.replicas)
  return listed.length > 0 ? listed : loadReplicas(file)
}

const serving_of = async (control, replica) => {
  const value = typeof replica === 'string' ? await control.status(replica) : await replicaStatus(replica)
  return Number(value?.serving_seq ?? -1)
}

const settled = async (control, seq, options) => {
  const replicas = await replicas_of(options.replicas)
  if (replicas.length === 0) return
  const deadline = Date.now() + options.wait
  while (Date.now() < deadline) {
    const values = await Promise.all(replicas.map((replica) => serving_of(control, replica).catch(the_error)))
    if (values.every((value) => typeof value === 'number' && value >= seq)) return
    await new Promise((resolve) => setTimeout(resolve, POLL))
  }
  throw new Error('dnsrex: replicas did not catch up before the deadline')
}

export const createProvider = (control = createControl()) => {
  return {
    async present(entry) {
      const options = settings()
      const state = await read_zone(control)
      const reply = await publish(control, mutate(entry, options.ttl), state, options.retries)
      if (reply.changed) await settled(control, reply.seq, options)
    },
    async cleanup(entry) {
      const options = settings()
      const state = await read_zone(control)
      await publish(control, desired(entry, options.ttl), state, options.retries)
    },
  }
}
