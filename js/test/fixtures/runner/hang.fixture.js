import { beforeAll, describe, test } from 'test:runner'

test('a promise that never settles is killed by the timeout', () => new Promise(() => {}))

describe('a suite stuck in beforeAll', () => {
  beforeAll(() => new Promise(() => {}))

  test('never runs', () => {})
})
