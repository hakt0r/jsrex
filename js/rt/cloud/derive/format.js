const HEX32 = /^[0-9a-f]{32}$/i
const TARGETS = { NS: '&', CNAME: 'C', PTR: '^' }
const OCTAL = { ' ': '\\040', ':': '\\072', '\\': '\\\\' }

const escape_txt = (value) => String(value).replace(/[ :\\]/g, (char) => OCTAL[char])

const expand = (value) => {
  const [left, right] = value.includes('::') ? value.split('::') : [value, null]
  const head = left === '' ? [] : left.split(':')
  const tail = right ? right.split(':') : []
  const fill = right === null ? 0 : Math.max(0, 8 - head.length - tail.length)
  return [...head, ...Array(fill).fill('0'), ...tail].map((group) => group.padStart(4, '0')).join('').toLowerCase()
}

const aaaa = (value) => (HEX32.test(value) ? value.toLowerCase() : expand(value))

const suffix = (ttl) => (ttl == null ? '' : ':' + ttl)

const soa = ({ owner, mname, rname, serial, refresh, retry, expire, minimum }) =>
  `. ${owner}:${mname}:${rname}:${serial}:${refresh}:${retry}:${expire}:${minimum}`

const line_of = (record) => {
  if (record.type === 'SOA') return soa(record)
  if (record.type === 'TXT') return `' ${record.owner}:${escape_txt(record.value)}${suffix(record.ttl)}`
  if (record.type === 'A') return `${record.ptr ? '+' : '='} ${record.owner}:${record.value}${suffix(record.ttl)}`
  if (record.type === 'AAAA') return `6 ${record.owner}:${aaaa(record.value)}${suffix(record.ttl)}`
  if (record.type === 'MX') return `@ ${record.owner}:${record.exchange}:${record.preference}${suffix(record.ttl)}`
  if (record.type === 'SRV') return `S ${record.owner}:${record.target}:${record.port}:${record.priority}:${record.weight}${suffix(record.ttl)}`
  return `${TARGETS[record.type]} ${record.owner}:${record.value}${suffix(record.ttl)}`
}

const by_name = (left, right) => (left.apex < right.apex ? -1 : left.apex > right.apex ? 1 : 0)

const block = (zone) => {
  const soa = zone.records.filter((record) => record.type === 'SOA').map(line_of)
  const rest = zone.records.filter((record) => record.type !== 'SOA').map(line_of).sort()
  return [...soa, ...rest].join('\n')
}

export const emit = ({ headTtl = 300, zones = [] }) => {
  const blocks = [...zones].sort(by_name).map((zone) => block(zone) + '\n\n')
  return `$TTL ${headTtl}\n\n${blocks.join('')}`
}
