const DEFAULT_REPLAY_WINDOW = 15 * 60_000
const DEFAULT_RATE_WINDOW = 60_000
const MIN_RATE_WINDOW = 1
const MAX_BUCKETS = 4_096
const REPLAY_PREFIX = 'replay:'
const RATE_PREFIX = 'rate:'
const REVOKED_PREFIX = 'revoked:'

const noop = () => {}

const deny = (error, status) => ({ error, status })

const finite = (value, fallback) => (Number.isFinite(value) ? value : fallback)

const identity = (principal) =>
  principal?.jti ?? principal?.id ?? principal?.sub ?? principal?.kind ?? null

const normalize_revoked = (value) => {
  if (value instanceof Set) return [...value].map(String)
  if (Array.isArray(value)) return value.map(String)
  return []
}

const normalize_rate = (value) => {
  if (value === true) return { limit: 60, windowMs: DEFAULT_RATE_WINDOW }
  if (!value || !Number.isFinite(value.limit) || value.limit <= 0) return null
  return {
    limit: Math.floor(value.limit),
    windowMs: Math.max(MIN_RATE_WINDOW, finite(value.windowMs, DEFAULT_RATE_WINDOW)),
  }
}

export function createDeployGuard(options = {}) {
  const store = options.store ?? null
  require_store(store)
  const config = build_guard(options)
  const admit =
    store === null
      ? (principal, host = null, choice = {}) => admit_local(config, principal, host, choice)
      : (principal, host = null, choice = {}) => admit_stored(store, config, principal, host, choice)
  const revoke =
    store === null ? (key) => revoke_local(config, key) : (key) => revoke_stored(store, config, key)
  const isRevoked =
    store === null
      ? (principal) => is_revoked(config.revoked, config.extra_revocation, principal)
      : (principal) => is_revoked_stored(store, config, principal)
  const reset = store === null ? () => reset_local(config) : () => reset_stored(store, config)
  return { admit, revoke, isRevoked, reset, replay: config.replay }
}

const build_guard = (options) => ({
  replay: options.replay === true,
  replayWindow: Math.max(1_000, finite(options.replayTtl, DEFAULT_REPLAY_WINDOW)),
  clock: typeof options.now === 'function' ? options.now : Date.now,
  revoked: new Set(normalize_revoked(options.revoked)),
  extra_revocation: typeof options.revoked === 'function' ? options.revoked : null,
  rate: normalize_rate(options.rateLimit),
  seen: new Map(),
  buckets: new Map(),
})

const admit_local = (config, principal, host, { replay: consume = false } = {}) => {
  const now = config.clock()
  prune(config.seen, now)
  bound_buckets(config.buckets, now)
  if (is_revoked(config.revoked, config.extra_revocation, principal)) return deny('revoked', 401)
  const retryAfter = over_rate(config.buckets, config.rate, principal, host, now)
  if (retryAfter > 0) return { ...deny('rate_limited', 429), retryAfter }
  if (!consume || !config.replay) return null
  return remember(config.seen, principal, now, config.replayWindow)
}

const admit_stored = async (store, config, principal, host, { replay: consume = false } = {}) => {
  const now = config.clock()
  if (await is_revoked_stored(store, config, principal, now)) return deny('revoked', 401)
  const retryAfter = await over_rate_stored(store, config.rate, principal, host, now)
  if (retryAfter > 0) return { ...deny('rate_limited', 429), retryAfter }
  if (!consume || !config.replay) return null
  return remember_stored(store, principal, now, config.replayWindow)
}

const revoke_local = (config, key) => {
  if (key != null) config.revoked.add(String(key))
}

const revoke_stored = async (store, config, key) => {
  if (key == null) return
  const id = String(key)
  config.revoked.add(id)
  const target = `${REVOKED_PREFIX}${id}`
  await with_lock(store, target, () => store.set(target, entry({ expiresAt: 0 }), 0))
}

const is_revoked_stored = async (store, config, principal, now = config.clock()) => {
  if (is_revoked(config.revoked, config.extra_revocation, principal)) return true
  const key = identity(principal)
  if (key === null) return false
  return (await read_entry(store, `${REVOKED_PREFIX}${key}`, now)) !== null
}

const reset_local = (config) => {
  config.seen.clear()
  config.buckets.clear()
}

const reset_stored = async (store, config) => {
  reset_local(config)
  if (typeof store.scan !== 'function') return
  await clear_prefix(store, REPLAY_PREFIX)
  await clear_prefix(store, RATE_PREFIX)
}

const clear_prefix = async (store, prefix) => {
  const keys = await store.scan(prefix)
  for (const key of keys) await store.delete(key_of(key))
}

const key_of = (entry) => (Array.isArray(entry) ? entry[0] : entry)

const remember = (seen, principal, now, window) => {
  const key = identity(principal)
  if (key === null) return null
  if (seen.has(key)) return deny('replayed', 401)
  seen.set(key, expiry_of(principal, now, window))
  return null
}

const remember_stored = async (store, principal, now, window) => {
  const key = identity(principal)
  if (key === null) return null
  const target = `${REPLAY_PREFIX}${key}`
  return with_lock(store, target, () => remember_locked(store, principal, target, now, window))
}

const remember_locked = async (store, principal, target, now, window) => {
  if ((await read_entry(store, target, now)) !== null) return deny('replayed', 401)
  const expiresAt = expiry_of(principal, now, window)
  await store.set(target, entry({ expiresAt }), Math.max(0, expiresAt - now))
  return null
}

const expiry_of = (principal, now, window) => {
  const expires = Number.isFinite(principal?.exp) ? principal.exp * 1000 : 0
  return Math.max(now + 1_000, expires, now + window)
}

const prune = (seen, now) => {
  for (const [key, expires] of seen) if (expires <= now) seen.delete(key)
}

const bound_buckets = (buckets, now) => {
  if (buckets.size <= MAX_BUCKETS) return
  for (const [key, bucket] of buckets) if (bucket.resetAt <= now) buckets.delete(key)
  while (buckets.size > MAX_BUCKETS) buckets.delete(buckets.keys().next().value)
}

const is_revoked = (revoked, extra, principal) => {
  const key = identity(principal)
  if (key !== null && revoked.has(key)) return true
  return typeof extra === 'function' && extra(principal) === true
}

const over_rate = (buckets, rate, principal, host, now) => {
  if (rate === null) return 0
  const key = `${identity(principal) ?? 'anonymous'}:${host ?? '*'}`
  const bucket = buckets.get(key)
  if (!bucket || bucket.resetAt <= now) {
    buckets.set(key, { count: 1, resetAt: now + rate.windowMs })
    return 0
  }
  if (bucket.count >= rate.limit) return retry_after(bucket, now)
  bucket.count += 1
  return 0
}

const over_rate_stored = async (store, rate, principal, host, now) => {
  if (rate === null) return 0
  const key = `${RATE_PREFIX}${identity(principal) ?? 'anonymous'}:${host ?? '*'}`
  return with_lock(store, key, () => charge_bucket(store, key, rate, now))
}

const charge_bucket = async (store, key, rate, now) => {
  const bucket = await read_entry(store, key, now)
  if (bucket === null || bucket.resetAt <= now) return start_bucket(store, key, rate, now)
  if (bucket.count >= rate.limit) return retry_after(bucket, now)
  return extend_bucket(store, key, bucket, now)
}

const start_bucket = async (store, key, rate, now) => {
  const resetAt = now + rate.windowMs
  await store.set(key, entry({ count: 1, resetAt, expiresAt: resetAt }), rate.windowMs)
  return 0
}

const extend_bucket = async (store, key, bucket, now) => {
  const value = { count: bucket.count + 1, resetAt: bucket.resetAt, expiresAt: bucket.resetAt }
  await store.set(key, entry(value), Math.max(0, bucket.resetAt - now))
  return 0
}

const retry_after = (bucket, now) => Math.max(1, Math.ceil((bucket.resetAt - now) / 1000))

const entry = (value) => JSON.stringify(value)

const parse_entry = (raw) => (typeof raw === 'string' ? JSON.parse(raw) : raw)

const is_expired = (value, now) =>
  Number.isFinite(value?.expiresAt) && value.expiresAt > 0 && value.expiresAt <= now

const with_lock = (store, key, task) =>
  typeof store.lock === 'function' ? store.lock(key, task) : task()

const read_entry = async (store, key, now) => {
  const raw = await store.get(key)
  if (raw == null) return null
  const value = parse_entry(raw)
  if (!is_expired(value, now)) return value
  await store.delete(key).catch(noop)
  return null
}

const require_store = (store) => {
  if (store === null) return
  const valid =
    typeof store.get === 'function' && typeof store.set === 'function' && typeof store.delete === 'function'
  if (!valid) throw new TypeError('deploy guard: store must expose get, set and delete')
}
