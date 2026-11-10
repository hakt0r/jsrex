import { describe, test, expect } from 'test:runner'

describe('sized suite', () => {
  test('inherits the suite size', () => {
    expect(2 * 2).toBe(4)
  })

  test('stays medium', () => {
    expect([1, 2, 3]).toHaveLength(3)
  })
}).size('m')

describe('small again', () => {
  test('a tiny test', () => {
    expect('xl'.length).toBe(2)
  })
}).size('xs')

test('an extra-large test', () => {
  expect({ id: 1 }).toEqual({ id: 1 })
}).size('xl')
