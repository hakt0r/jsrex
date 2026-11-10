import { Command, env } from 'rt:std'

const PUBLIC_V4 = '203.0.113.10'
const PUBLIC_V6 = '2001:db8::1'

const expected_v4 = () => env('PUBLIC_V4') ?? PUBLIC_V4
const expected_v6 = () => env('PUBLIC_V6') ?? PUBLIC_V6

const lookup = async (family, domain) => {
  const run = await new Command('getent', {
    args: [family, domain],
    stdout: { encoding: 'utf8' },
    stderr: { encoding: 'utf8' },
  }).output()
  if (!run.success) return []
  const addresses = run.stdout.split('\n').map((line) => line.split(' ')[0]).filter(Boolean)
  return [...new Set(addresses)].sort()
}

const difference = (domain, record, want, got) => {
  if (got.length === 0) return `${domain} has no ${record} (want ${want})`
  if (got.every((address) => address === want)) return null
  return `${domain} ${record} is [${got.join(',')}] (want ${want})`
}

const inspect = async (raw) => {
  const domain = raw.startsWith('*.') ? raw.slice(2) : raw
  const [v4, v6] = await Promise.all([lookup('ahostsv4', domain), lookup('ahostsv6', domain)])
  const want = [difference(domain, 'A', expected_v4(), v4), difference(domain, 'AAAA', expected_v6(), v6)]
  return want.filter(Boolean)
}

export const dnsMismatches = async (domains) => (await Promise.all(domains.map(inspect))).flat()
