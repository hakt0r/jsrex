// render-filters — the standard filter names, aliases and canonical kinds.

export const FILTER_NAMES = Object.freeze(['nearest', 'bilinear', 'fast', 'good', 'best'])

export const FILTER_ALIASES = Object.freeze([0xffff, 0xffff, 0, 1, 1])

const KIND_BY_NAME = new Map([
  ['nearest', 'nearest'],
  ['fast', 'nearest'],
  ['bilinear', 'bilinear'],
  ['good', 'bilinear'],
  ['best', 'bilinear'],
])

export const canonical_filter = (name) => KIND_BY_NAME.get(String(name ?? '').toLowerCase()) ?? null

const picture_filter = (picture) => canonical_filter(picture?.values?.filter) ?? 'nearest'

export const renderer_filter = (picture) => picture_filter(picture) === 'bilinear' ? 'linear' : 'nearest'
