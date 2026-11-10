// Formatting for the module dashboard: sizes, rates, durations and bars.

const UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB']

export const bytes = (value) => {
  let amount = Math.max(Number(value) || 0, 0)
  let unit = 0
  while (amount >= 1024 && unit < UNITS.length - 1) {
    amount /= 1024
    unit += 1
  }
  const digits = unit === 0 || amount >= 100 ? 0 : 1
  return `${amount.toFixed(digits)} ${UNITS[unit]}`
}

export const rate = (value) => (value > 0 ? `${bytes(value)}/s` : '—')

export const duration = (seconds) => {
  if (!Number.isFinite(seconds) || seconds <= 0) return '—'
  if (seconds < 1) return '<1s'
  if (seconds < 60) return `${Math.round(seconds)}s`
  const minutes = Math.floor(seconds / 60)
  const rest = Math.round(seconds % 60)
  return `${minutes}m${rest < 10 ? '0' : ''}${rest}s`
}

export const percent = (ratio) => `${Math.round(Math.min(Math.max(ratio, 0), 1) * 100)}%`

export const bar = (ratio, width) => {
  const cells = Math.max(0, Math.floor(width))
  const filled = Math.round(Math.min(Math.max(ratio, 0), 1) * cells)
  return '█'.repeat(filled) + '░'.repeat(cells - filled)
}
