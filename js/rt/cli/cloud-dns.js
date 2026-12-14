// `cloud dns` record commands.
import { print_json, require_option, send, the_error } from './cloud-client.js'

const DNS_TYPES = new Set(['A', 'AAAA', 'CNAME', 'MX', 'TXT', 'NS', 'SRV', 'PTR'])

export const run_dns = async (ctx, options, operands) => {
  const [op, zone, owner, type, value] = operands
  if (op === 'add') return dns_add(ctx, options, { zone, owner, type, value })
  if (op === 'rm') return dns_remove(ctx, options, { zone, owner, type })
  throw new Error('cloud: dns needs add or rm')
}

const dns_add = async (ctx, options, { zone, owner, type, value }) => {
  const entry = record_entry(owner, type, value, options.ttl)
  const saved = await zone_record_call(ctx, zone, { method: 'PUT', body: JSON.stringify(entry) })
  return report_saved(ctx, options, zone, `${entry.type} ${entry.owner}`, saved)
}

const dns_remove = async (ctx, options, { zone, owner, type }) => {
  const entry = remove_entry(owner, type)
  const query = `?owner=${encodeURIComponent(entry.owner)}&type=${encodeURIComponent(entry.type)}`
  const saved = await zone_record_call(ctx, zone, { method: 'DELETE', query })
  return report_saved(ctx, options, zone, `removed ${entry.type} ${entry.owner}`, saved)
}

const record_entry = (owner, type, value, ttl) => {
  const record = remove_entry(owner, type)
  record.value = require_option(value, 'value')
  if (Number.isInteger(ttl)) record.ttl = ttl
  return record
}

const remove_entry = (owner, type) => ({
  owner: require_option(owner, 'owner'),
  type: record_type(type),
})

const record_type = (type) => {
  const kind = require_option(type, 'type').toUpperCase()
  if (!DNS_TYPES.has(kind)) throw new Error('cloud: unknown record type ' + type)
  return kind
}

const zone_record_call = async (ctx, zone, init) => {
  const path = '/zone/' + encodeURIComponent(require_option(zone, 'zone')) + '/record' + (init.query ?? '')
  const response = await send(ctx, path, { method: init.method, headers: { 'content-type': 'application/json' }, body: init.body })
  return response.json().catch(the_error)
}

const report_saved = async (ctx, options, zone, detail, saved) => {
  const applied = options.noPublish === true ? null : await publish_dns(ctx)
  if (ctx.json) return print_json({ zone, detail, record: saved, apply: applied })
  console.log(`${detail} in ${zone} revision ${saved?.revision ?? '?'}${applied ? ', published seq ' + applied.dns?.seq : ', not published'}`)
}

const publish_dns = async (ctx) => {
  const response = await send(ctx, '/apply', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ only: ['dns'], force: true }),
  })
  return response.json()
}
