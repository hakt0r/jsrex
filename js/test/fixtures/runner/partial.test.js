import { test, expect, mock } from 'test:runner'
import { add, label } from './utils.js'

mock.module('./utils.js', async (importOriginal) => {
  const actual = await importOriginal()
  return { ...actual, label: () => 'mocked-label' }
})

test('keeps the real implementation for untouched exports', () => {
  expect(add(2, 3)).toBe(5)
  expect(label()).toBe('mocked-label')
})
