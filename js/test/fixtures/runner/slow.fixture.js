import { test } from 'test:runner'

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

test('an ordinary test over its 2s budget is flagged', async () => {
  await pause(2_100)
})

test('a heavy test has 30s of room', async () => {
  await pause(2_300)
}).size('xl')
