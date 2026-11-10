import { test, expect, mock } from 'test:runner'
import { banner } from './banner.js'

mock.module('./banner.js', () => ({
  banner: () => <i class="fake">fake</i>,
}))

test('transforms JSX inside a mock factory', () => {
  expect(banner().type).toBe('i')
})

test('transforms JSX in the test body', () => {
  const node = <b class="x">hi</b>
  expect(node.type).toBe('b')
  expect(node.props.class).toBe('x')
})
