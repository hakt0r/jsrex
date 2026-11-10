import { test, expect } from 'test:runner'
import { counter } from './shared.js'

test('does not see another file mock or global', () => {
  expect(counter).toBe(0)
  expect(globalThis.__leaked).toBeUndefined()
})
