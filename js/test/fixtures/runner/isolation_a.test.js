import { test, expect, mock } from 'test:runner'
import { counter } from './shared.js'

mock.module('./shared.js', () => ({ counter: 99, bump: () => 99 }))

test('sees its own mock', () => {
  globalThis.__leaked = true
  expect(counter).toBe(99)
})
