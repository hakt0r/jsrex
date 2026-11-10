import { h, Fragment } from '../../../vendor/preact/preact.mjs'

export { Fragment }

export function jsx(type, props, key) {
  return key === undefined ? h(type, props) : h(type, { ...props, key })
}

export const jsxs = jsx
