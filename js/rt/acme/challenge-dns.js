import { Command } from '../process.js'

const DEFAULT_WAIT = 0

const as_hook = (value) => (Array.isArray(value) ? value.map(String) : [String(value)])

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const run = async (hook, step, env) => {
  const [bin, ...args] = as_hook(hook)
  const result = await new Command(bin, {
    args: [...args, step],
    env,
    stdout: { encoding: 'utf-8' },
    stderr: { encoding: 'utf-8' },
  }).output()
  if (!result.success) {
    const detail = result.stderr.trim() || `exit ${result.code ?? result.signal ?? 'unknown'}`
    throw new Error(`acme: dns-01 hook ${step} failed: ${detail}`)
  }
  return result.stdout.trim()
}

export const hookEnv = ({ domain, record, value, token, wildcard }) => ({
  ACME_CHALLENGE: 'dns-01',
  ACME_DOMAIN: domain,
  ACME_RECORD: record,
  ACME_VALUE: value,
  ACME_TOKEN: token,
  ACME_WILDCARD: wildcard ? '1' : '',
  CERTBOT_DOMAIN: domain,
  CERTBOT_VALIDATION: value,
})

export function dnsProvider(config = {}) {
  if (typeof config.present === 'function' && typeof config.cleanup === 'function') {
    return { present: config.present, cleanup: config.cleanup, wait: config.wait ?? DEFAULT_WAIT }
  }
  const hook = config.hook ?? config.exec
  if (hook == null || String(hook) === '') {
    throw new Error('acme: dns-01 needs a hook (acme.hook) or present/cleanup callbacks')
  }
  const wait = Number(config.wait ?? DEFAULT_WAIT)
  return {
    async present(entry) {
      await run(hook, 'add', hookEnv(entry))
      if (Number.isFinite(wait) && wait > 0) await sleep(wait)
    },
    async cleanup(entry) {
      await run(hook, 'remove', hookEnv(entry))
    },
    wait,
  }
}
