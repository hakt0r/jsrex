import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

export const config_env = (tls) => {
  const dir = mkdtempSync(join(tmpdir(), 'jsrex-bench-config-'))
  writeFileSync(join(dir, 'config.json'), `${JSON.stringify({ tls })}\n`)
  return { JSREX_CONFIG_DIR: dir }
}
