const HEX32 = /^[0-9a-f]{32}$/i
const TARGETS = { NS: '&', CNAME: 'C', PTR: '^' }
const TTL = /^\d+$/

const split_ttl = (parts, count) => {
  if (parts.length === count) return { parts, ttl: null }
  if (parts.length !== count + 1) return null
  const ttl = Number(parts[count])
  return Number.isFinite(ttl) ? { parts: parts.slice(0, count), ttl } : null
}

const number_or = (value) => (TTL.test(value) ? Number(value) : null)

const unescape_txt = (text) => String(text).replace(/\\(\d{3}|\\)/g, (_, part) => (part === '\\' ? '\\' : String.fromCharCode(Number.parseInt(part, 8))))

const parse_soa = (rest) => {
  const parts = rest.split(':')
  if (parts.length !== 8) return null
  const [owner, mname, rname, serial, refresh, retry, expire, minimum] = parts
  return { type: 'SOA', owner, mname, rname, serial: Number(serial), refresh: Number(refresh), retry: Number(retry), expire: Number(expire), minimum: Number(minimum) }
}

const parse_target = (type, rest) => {
  const split = split_ttl(rest.split(':'), 2)
  if (!split) return null
  return { type, owner: split.parts[0], value: split.parts[1], ttl: split.ttl }
}

const parse_address = (type, rest, ptr) => {
  const split = split_ttl(rest.split(':'), 2)
  if (!split) return null
  return { type, ptr, owner: split.parts[0], value: split.parts[1], ttl: split.ttl }
}

const parse_aaaa = (rest) => {
  const at = rest.indexOf(':')
  if (at < 0) return null
  const owner = rest.slice(0, at)
  const tail = rest.slice(at + 1)
  if (HEX32.test(tail)) return { type: 'AAAA', owner, value: tail, ttl: null }
  const last = tail.lastIndexOf(':')
  if (last < 0) return { type: 'AAAA', owner, value: tail, ttl: null }
  const ttl = number_or(tail.slice(last + 1))
  if (ttl === null) return { type: 'AAAA', owner, value: tail, ttl: null }
  return { type: 'AAAA', owner, value: tail.slice(0, last), ttl }
}

const parse_mx = (rest) => {
  const split = split_ttl(rest.split(':'), 3)
  if (!split) return null
  return { type: 'MX', owner: split.parts[0], exchange: split.parts[1], preference: Number(split.parts[2]), ttl: split.ttl }
}

const parse_txt = (rest) => {
  const at = rest.indexOf(':')
  if (at < 0) return null
  const owner = rest.slice(0, at)
  const tail = rest.slice(at + 1)
  const last = tail.lastIndexOf(':')
  const ttl = last < 0 ? null : number_or(tail.slice(last + 1))
  if (ttl === null) return { type: 'TXT', owner, value: unescape_txt(tail), ttl: null }
  return { type: 'TXT', owner, value: unescape_txt(tail.slice(0, last)), ttl }
}

const parse_srv = (rest) => {
  const split = split_ttl(rest.split(':'), 5)
  if (!split) return null
  return { type: 'SRV', owner: split.parts[0], target: split.parts[1], port: Number(split.parts[2]), priority: Number(split.parts[3]), weight: Number(split.parts[4]), ttl: split.ttl }
}

const parse_record = (kind, rest) => {
  if (kind === '.') return parse_soa(rest)
  if (kind === "'") return parse_txt(rest)
  if (kind === '=') return parse_address('A', rest, false)
  if (kind === '+') return parse_address('A', rest, true)
  if (kind === '6' || kind === '3') return parse_aaaa(rest)
  if (kind === '@') return parse_mx(rest)
  if (kind === 'S') return parse_srv(rest)
  const type = Object.keys(TARGETS).find((name) => TARGETS[name] === kind)
  return type ? parse_target(type, rest) : null
}

export const parse = (input) => {
  const lines = String(input).replace(/\r\n/g, '\n').split('\n')
  const zones = []
  let headTtl = 300
  let current = null
  for (const line of lines) {
    if (line.startsWith('$TTL ')) headTtl = number_or(line.slice(5).trim()) ?? headTtl
    else if (line === '' || line.startsWith('#')) continue
    else {
      const record = parse_record(line[0], line.slice(1).trim())
      if (record === null) continue
      if (record.type === 'SOA') {
        current = { apex: record.owner, records: [] }
        zones.push(current)
      }
      current?.records.push(record)
    }
  }
  return { headTtl, zones }
}
