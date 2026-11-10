import { describe, test, it, expect, beforeEach, afterEach, beforeAll, afterAll } from 'test:runner'

const awaited = await Promise.resolve(41)
const order = []

describe('User Module', () => {
  beforeAll(() => order.push('beforeAll'))
  beforeEach(() => order.push('beforeEach'))
  afterEach(() => order.push('afterEach'))
  afterAll(() => order.push('afterAll'))

  test('runs hooks in order', () => {
    order.push('test')
    expect(order).toEqual(['beforeAll', 'beforeEach', 'test'])
  })

  it('supports async assertions', async () => {
    const user = await Promise.resolve({ id: 1, name: 'Alice' })
    expect(user.name).toBe('Alice')
    expect(user).toEqual({ id: 1, name: 'Alice' })
  })

  it('supports resolves and rejects', async () => {
    await expect(Promise.resolve(3)).resolves.toBe(3)
    await expect(Promise.reject(new Error('nope'))).rejects.toThrow('nope')
  })

  it('runs after top-level await', () => {
    expect(awaited + 1).toBe(42)
  })

  test.skip('is skipped', () => {
    expect(true).toBe(false)
  })

  test.todo('is a todo')

  test.concurrent('runs concurrently with its sibling', async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(1).toBe(1)
  })

  test.concurrent('also runs concurrently', async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
    expect(2).toBe(2)
  })
})

describe('Modifiers', () => {
  test('covers the common matchers', () => {
    const value = [1, 2, 3]
    expect(value).toHaveLength(3)
    expect(value).toContain(2)
    expect({ nested: { ok: true } }).toHaveProperty('nested.ok', true)
    expect('hello').toMatch(/ell/)
  })
})
