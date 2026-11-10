// The CSS selector parser for the headless DOM. It turns a selector string into
// a list of groups, each group a left-to-right sequence of
// `{ combinator, compound }` parts (the first part's combinator is `null`).
// `dom/selector-match.js` evaluates the structure. The supported subset is type,
// `*`, `#id`, `.class`, attribute selectors with the full operator set and `i`/`s`
// flags, the four combinators (descendant, `>`, `+`, `~`) and the structural
// pseudos `:first-child`, `:last-child`, `:nth-child(...)`, `:first-of-type`,
// `:last-of-type`, `:only-child`, `:only-of-type`, `:nth-of-type(...)`, `:empty`,
// `:root`, `:not(...)`, `:is(...)` and `:where(...)`. Anything else throws a
// `SyntaxError` DOMException at parse time: a selector the subset cannot honour is
// a loud error, not a wrong answer.
//
// These are top-level `const`s in the shared boot-fragment scope. They only run
// after every fragment has been evaluated, so mutual references resolve.
const ATTRIBUTE_OPERATORS = ['~=', '|=', '^=', '$=', '*=', '=']
const NAMED_IDENTIFIER = /^-?[A-Za-z_][\w-]*/
const BARE_WORD = /^[-\w]+/

const selector_error = (parser) => new DOMException(`jsrex DOM: unsupported selector "${parser.input}"`, 'SyntaxError')

const peek_char = (parser) => parser.input[parser.cursor]

const skip_spaces = (parser) => {
  const start = parser.cursor
  while (/\s/.test(parser.input[parser.cursor] ?? '')) parser.cursor++
  return parser.cursor > start
}

const parse_selector = (selector) => {
  const parser = { input: String(selector), cursor: 0 }
  const groups = parse_group_list(parser)
  skip_spaces(parser)
  if (parser.cursor < parser.input.length) throw selector_error(parser)
  return groups
}

const parse_group_list = (parser) => {
  const groups = [parse_sequence(parser)]
  skip_spaces(parser)
  while (peek_char(parser) === ',') {
    parser.cursor++
    groups.push(parse_sequence(parser))
    skip_spaces(parser)
  }
  return groups
}

const parse_sequence = (parser) => {
  skip_spaces(parser)
  const parts = [{ combinator: null, compound: parse_compound(parser) }]
  for (;;) {
    const spaced = skip_spaces(parser)
    const combinator = peek_char(parser)
    if (combinator === '>' || combinator === '+' || combinator === '~') {
      parser.cursor++
      skip_spaces(parser)
      parts.push({ combinator, compound: parse_compound(parser) })
    } else if (spaced && combinator !== undefined && combinator !== ',') {
      parts.push({ combinator: ' ', compound: parse_compound(parser) })
    } else {
      return parts
    }
  }
}

const parse_compound = (parser) => {
  const compound = { tag: null, id: null, classes: [], attributes: [], pseudos: [] }
  let found = false
  const start = peek_char(parser)
  if (start === '*') {
    compound.tag = '*'
    parser.cursor++
    found = true
  } else if (/[A-Za-z_]/.test(start ?? '')) {
    compound.tag = parse_identifier(parser).toLowerCase()
    found = true
  }
  for (;;) {
    const char = peek_char(parser)
    if (char === '#') {
      parser.cursor++
      compound.id = parse_identifier(parser)
      found = true
    } else if (char === '.') {
      parser.cursor++
      compound.classes.push(parse_identifier(parser))
      found = true
    } else if (char === '[') {
      compound.attributes.push(parse_attribute(parser))
      found = true
    } else if (char === ':') {
      compound.pseudos.push(parse_pseudo(parser))
      found = true
    } else break
  }
  if (!found) throw selector_error(parser)
  return compound
}

const parse_identifier = (parser) => {
  const match = NAMED_IDENTIFIER.exec(parser.input.slice(parser.cursor))
  if (match === null) throw selector_error(parser)
  parser.cursor += match[0].length
  return match[0]
}

const parse_word = (parser) => {
  const match = BARE_WORD.exec(parser.input.slice(parser.cursor))
  if (match === null) throw selector_error(parser)
  parser.cursor += match[0].length
  return match[0]
}

const parse_attribute = (parser) => {
  parser.cursor++
  skip_spaces(parser)
  const attribute = { name: parse_identifier(parser), operator: null, value: null, insensitive: false }
  skip_spaces(parser)
  const operator = ATTRIBUTE_OPERATORS.find((candidate) => parser.input.startsWith(candidate, parser.cursor))
  if (operator !== undefined) {
    parser.cursor += operator.length
    skip_spaces(parser)
    attribute.operator = operator
    attribute.value = parse_attribute_value(parser)
    attribute.insensitive = parse_attribute_flag(parser)
  }
  skip_spaces(parser)
  if (peek_char(parser) !== ']') throw selector_error(parser)
  parser.cursor++
  return attribute
}

const parse_attribute_value = (parser) => {
  const quote = peek_char(parser)
  if (quote !== '"' && quote !== "'") return parse_word(parser)
  const end = parser.input.indexOf(quote, parser.cursor + 1)
  if (end === -1) throw selector_error(parser)
  const value = parser.input.slice(parser.cursor + 1, end)
  parser.cursor = end + 1
  return value
}

const parse_attribute_flag = (parser) => {
  skip_spaces(parser)
  const flag = (peek_char(parser) ?? '').toLowerCase()
  if (flag !== 'i' && flag !== 's') return false
  parser.cursor++
  return flag === 'i'
}

const parse_pseudo = (parser) => {
  parser.cursor++
  const name = parse_identifier(parser).toLowerCase()
  if (peek_char(parser) !== '(') return { name, argument: null }
  parser.cursor++
  const argument = parse_pseudo_argument(parser, name)
  if (peek_char(parser) !== ')') throw selector_error(parser)
  parser.cursor++
  return { name, argument }
}

const parse_pseudo_argument = (parser, name) => {
  if (name === 'not' || name === 'is' || name === 'where') return parse_group_list(parser)
  const end = parser.input.indexOf(')', parser.cursor)
  if (end === -1) throw selector_error(parser)
  const argument = parser.input.slice(parser.cursor, end).trim()
  parser.cursor = end
  return argument
}
