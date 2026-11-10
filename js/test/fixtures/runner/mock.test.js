import { describe, test, expect, fn, mock, spyOn } from 'test:runner'
import { userName } from './payment.js'

mock.module('./api.js', () => ({
  fetchUser: fn().mockResolvedValue({ id: 1, name: 'Alice' }),
  helper: () => 'mocked-helper',
  default: { name: 'mocked-default' },
}))

describe('payment', () => {
  test('uses the mocked API module', async () => {
    expect(await userName(1)).toBe('Alice')
  })

  test('the mock is a spy', async () => {
    const { fetchUser } = await import('./api.js')
    expect(fetchUser).toHaveBeenCalled()
    expect(fetchUser).toHaveBeenLastCalledWith(1)
  })

  test('spyOn wraps a real object', () => {
    const clock = { now: () => 1 }
    const spy = spyOn(clock, 'now').mockReturnValue(42)
    expect(clock.now()).toBe(42)
    expect(spy).toHaveBeenCalledTimes(1)
    spy.mockRestore()
    expect(clock.now()).toBe(1)
  })
})
