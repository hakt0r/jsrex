#!/usr/bin/env deno run --allow-read
const DEFAULT_INPUT = '/etc/tinydns/root/data'
const DEFAULT_MNAME = 'ns1.infra.example'
const SOA_REST = '1:3600:600:86400:60'

const args = Deno.args
const input = args.find((arg) => !arg.startsWith('--')) ?? DEFAULT_INPUT
const excluded = new Set(args
  .filter((arg) => arg.startsWith('--exclude='))
  .flatMap((arg) => arg.slice('--exclude='.length).split(','))
  .map((apex) => apex.trim().toLowerCase())
  .filter(Boolean))

const ttl_of = (value) => (/^\d+$/.test(value ?? '') ? value : null)
const suffix = (ttl) => (ttl ? `:${ttl}` : '')
const is_sub = (name, apex) => name === apex || name.endsWith(`.${apex}`)

const fields_of = (line) => line.slice(1).trim().split(':')

const ns_of = (fields) => ({ owner: fields[0], line: `& ${fields[0]}:${fields[2]}${suffix(ttl_of(fields[3]))}` })
const a_of = (fields) => ({ owner: fields[0], line: `= ${fields[0]}:${fields[1]}${suffix(ttl_of(fields[2]))}` })
const plus_of = (fields) => ({ owner: fields[0], line: `+ ${fields[0]}:${fields[1]}${suffix(ttl_of(fields[2]))}` })
const aaaa_of = (fields) => ({ owner: fields[0], line: `6 ${fields[0]}:${fields[1]}${suffix(ttl_of(fields[2]))}` })
const mx_of = (fields) => ({ owner: fields[0], line: `@ ${fields[0]}:${fields[2]}:${fields[3]}${suffix(ttl_of(fields[4]))}` })
const cname_of = (fields) => ({ owner: fields[0], line: `C ${fields[0]}:${fields[1]}${suffix(ttl_of(fields[2]))}` })

const split_text = (rest) => {
  const match = /^(.*):(\d+)$/s.exec(rest)
  return match === null ? { value: rest, ttl: null } : { value: match[1], ttl: match[2] }
}

const txt_of = (fields) => {
  const text = split_text(fields.slice(1).join(':'))
  return { owner: fields[0], line: `' ${fields[0]}:${text.value}${suffix(text.ttl)}` }
}

const PARSERS = {
  '.': ns_of,
  '&': ns_of,
  '=': a_of,
  '+': plus_of,
  '6': aaaa_of,
  '3': aaaa_of,
  '@': mx_of,
  C: cname_of,
  "'": txt_of,
}

const parse = (line) => {
  const parser = PARSERS[line[0]]
  return parser === undefined ? null : parser(fields_of(line))
}

const data_lines = (text) => text
  .split('\n')
  .map((line) => line.trim())
  .filter((line) => line.length > 0 && !line.startsWith('#') && !line.startsWith('$'))

const apexes_of = (lines) => [...new Set(lines
  .filter((line) => line[0] === '.')
  .map((line) => parse(line))
  .filter((record) => record !== null)
  .map((record) => record.owner))]
  .filter((apex) => !excluded.has(apex))
  .sort()

const owned_by = (apexes, name) => apexes
  .filter((apex) => is_sub(name, apex))
  .sort((left, right) => right.length - left.length)[0] ?? null

const collect = (lines, apexes) => {
  const zones = new Map(apexes.map((apex) => [apex, new Map()]))
  for (const line of lines) {
    const record = parse(line)
    if (record === null) continue
    const apex = owned_by(apexes, record.owner)
    if (apex === null) continue
    zones.get(apex).set(record.line, record)
  }
  return zones
}

const mname_of = (records) => [...records.values()]
  .map((record) => /^& \S+?:([^:\s]+)/.exec(record.line))
  .filter((match) => match !== null)
  .map((match) => match[1])[0] ?? DEFAULT_MNAME

const render_zone = (apex, records) => {
  const lines = [...records.keys()].sort()
  const soa = `. ${apex}:${mname_of(records)}:hostmaster.${apex}:${SOA_REST}`
  return [soa, ...lines]
}

const render = (apexes, zones) => [
  '$TTL 300',
  '',
  ...apexes.flatMap((apex) => [...render_zone(apex, zones.get(apex)), '']),
].join('\n')

const lines = data_lines(Deno.readTextFileSync(input))
const apexes = apexes_of(lines)
const output = render(apexes, collect(lines, apexes))
const target = args.find((arg) => arg.endsWith('.data'))

if (target === undefined) console.log(output)
else Deno.writeTextFileSync(target, output)
