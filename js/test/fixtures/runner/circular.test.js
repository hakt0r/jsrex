import { test, expect, mock } from 'test:runner'
import { a } from './cycle-a.js'

mock.module('./cycle-b.js', () => ({
  b: () => 'mock-b',
  throughA: () => 'mock-through-a',
}))

test('injects a mock into a circular import graph', () => {
  expect(a()).toBe('a:mock-b')
})
