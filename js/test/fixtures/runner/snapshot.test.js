import { test, expect } from 'test:runner'

test('matches an error snapshot', () => {
  expect(() => {
    throw new TypeError('boom in the parser')
  }).toThrowErrorMatchingSnapshot()
})

test('matches a value snapshot', () => {
  expect({ id: 1, tags: ['a', 'b'] }).toMatchSnapshot()
})
