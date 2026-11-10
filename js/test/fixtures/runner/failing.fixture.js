import { test, expect, fn } from 'test:runner'

test('fails with a readable diff', () => {
  expect({ id: 1, name: 'Alice' }).toEqual({ id: 1, name: 'Bob' })
})

test('fails with spy expectations', () => {
  const never = fn()
  expect(never).toHaveBeenCalled()
})
