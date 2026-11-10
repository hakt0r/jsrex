import { preserve_ephemeral } from '../derive/index.js'

const CRLF = /\r\n/g
const the_error = (error) => error
const as_empty = () => ''

export const normalize_zone = (text) => String(text ?? '').replace(CRLF, '\n')

export const apply_dns = async ({ plan, records = [], control, io, paths, dry, force }) => {
  if (plan.dns.errors.length > 0) return invalid(plan.dns.errors)
  const legacy = legacy_zones(records)
  if (legacy.length > 0) return unmanaged(legacy)
  const live = await control.zone().catch(the_error)
  if (live instanceof Error || live?.ok !== true) return unreachable(live)
  const baseline = await io.read(paths.fixture).catch(as_empty)
  const compiled = normalize_zone(plan.dns.text)
  const gate = baseline_gate(compiled, normalize_zone(baseline), force)
  if (gate !== null) return gate
  const merged = preserve_ephemeral(compiled, normalize_zone(live.text))
  const changed = normalize_zone(merged.text) !== normalize_zone(live.text)
  const report = { ...counts(plan, records), preserved: merged.preserved, changed, seq: live.seq, text: merged.text }
  if (dry || !changed) return { ok: true, ...report }
  const saved = await backup(io, paths, live)
  if (saved !== null) return saved
  return publish(control, merged.text, live, report)
}

const legacy_zones = (records) =>
  records
    .filter((record) => record?.kind === 'zone' && record.spec?.managed !== 'cloud')
    .map((record) => record.name)

const unmanaged = (zones) => ({
  ok: false,
  code: 'unmanaged',
  message: `${zones.join(', ')} are not cloud-managed; publish them from the dnsrex admin, not from the graph`,
})

const baseline_gate = (compiled, baseline, force) => {
  if (force || baseline === '' || compiled === baseline) return null
  return {
    ok: false,
    code: 'baseline',
    message: 'compiled zone differs from the captured baseline; pass --force',
    compiled,
    baseline,
  }
}

const backup = async (io, paths, live) => {
  const text = JSON.stringify({ seq: live.seq, at: new Date().toISOString(), text: live.text }, null, 2) + '\n'
  const written = await io.mkdir(paths.backupDir).then(() => io.write(paths.backup, text)).catch(the_error)
  return written instanceof Error ? { ok: false, code: 'backup', message: written.message } : null
}

const publish = async (control, text, live, report) => {
  const result = await control.publish(text, { ifSeq: live.seq }).catch(the_error)
  if (result instanceof Error || result?.ok !== true) return failed(result)
  return { ok: true, ...report, published: true, seq: Number(result.seq) || Number(live.seq) + 1 }
}

const counts = (plan, records = []) => ({
  derived: plan.dns.lines.filter((line) => line.origin === 'derived').length,
  explicit: plan.dns.lines.filter((line) => line.origin === 'explicit').length,
  shadowed: shadowed_count(records),
  locked: plan.dns.lines.filter((line) => line.locked === true).length,
})

const shadowed_count = (records) =>
  records
    .flatMap((record) => (record?.kind === 'zone' ? record.spec?.records ?? [] : []))
    .filter((entry) => entry?.shadow === true).length

const invalid = (errors) => ({ ok: false, code: 'validation', errors })
const unreachable = (live) => ({
  ok: false,
  code: 'control',
  message: live instanceof Error ? live.message : live?.message ?? 'dnsrex unreachable',
})
const failed = (result) => ({
  ok: false,
  code: 'publish',
  message: result instanceof Error ? result.message : result?.message ?? 'publish failed',
})
