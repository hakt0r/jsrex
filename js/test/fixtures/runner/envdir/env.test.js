import { assert, test } from 'test:runner'

import { env } from 'rt:std'

test('a directory config reaches the worker', () => {
  assert.equal(env('JSREX_FIXTURE_ENV'), 'from-config')
})
