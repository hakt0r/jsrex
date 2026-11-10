// The CSS selector matcher for the headless DOM, paired with the parser in
// `dom/selector.js`. Matching is right-to-left over a group's parts: the rightmost
// compound must match the element, then each earlier part must match a related node
// chosen by its combinator (descendant, `>`, `+`, `~`), recursing leftwards.
// `matches`/`closest` and `querySelector(All)` share this engine.
const attribute_matches = (element, attribute) => {
  if (!element.hasAttribute(attribute.name)) return false
  if (attribute.operator === null) return true
  const actual = element.getAttribute(attribute.name)
  if (attribute.insensitive) return compare_attribute(actual.toLowerCase(), attribute.value.toLowerCase(), attribute.operator)
  return compare_attribute(actual, attribute.value, attribute.operator)
}

const compare_attribute = (value, expected, operator) => {
  if (operator === '=') return value === expected
  if (expected === '') return false
  if (operator === '~=') return value.split(/\s+/).includes(expected)
  if (operator === '|=') return value === expected || value.startsWith(`${expected}-`)
  if (operator === '^=') return value.startsWith(expected)
  if (operator === '$=') return value.endsWith(expected)
  if (operator === '*=') return value.includes(expected)
  return false
}

const element_matches_any = (element, groups) =>
  groups.some((parts) => matches_sequence(element, parts, parts.length - 1))

const same_type_siblings = (element) =>
  element.parentElement === null
    ? []
    : element.parentElement.children.filter((node) => node.localName === element.localName)

const type_position = (element) => {
  const position = same_type_siblings(element).indexOf(element)
  return position === -1 ? -1 : position + 1
}

const match_pseudo = (element, pseudo) => {
  if (pseudo.name === 'first-child') return element.parentElement !== null && element.previousElementSibling === null
  if (pseudo.name === 'last-child') return element.parentElement !== null && element.nextElementSibling === null
  if (pseudo.name === 'nth-child') return match_nth_child(element, pseudo.argument)
  if (pseudo.name === 'first-of-type') return type_position(element) === 1
  if (pseudo.name === 'last-of-type') return type_position(element) === same_type_siblings(element).length
  if (pseudo.name === 'only-child') return element.parentElement !== null && element.parentElement.children.length === 1
  if (pseudo.name === 'only-of-type') return same_type_siblings(element).length === 1
  if (pseudo.name === 'nth-of-type') return nth_matches(String(pseudo.argument), type_position(element))
  if (pseudo.name === 'empty') return element.childNodes.length === 0
  if (pseudo.name === 'root') return element === element.ownerDocument?.documentElement
  if (pseudo.name === 'is' || pseudo.name === 'where') return element_matches_any(element, pseudo.argument)
  if (pseudo.name === 'not') return !element_matches_any(element, pseudo.argument)
  throw new DOMException(`jsrex DOM: unsupported pseudo-class ":${pseudo.name}"`, 'SyntaxError')
}

const match_nth_child = (element, argument) => {
  const parent = element.parentElement
  if (parent === null) return false
  return nth_matches(String(argument), parent.children.indexOf(element) + 1)
}

const nth_matches = (argument, index) => {
  const text = argument.toLowerCase().replace(/\s+/g, '')
  if (text === 'odd') return index % 2 === 1
  if (text === 'even') return index % 2 === 0
  if (/^[+-]?\d+$/.test(text)) return index === Number(text)
  const match = /^([+-]?\d*)n([+-]\d+)?$/.exec(text)
  if (match === null) throw new DOMException(`jsrex DOM: unsupported nth-child argument "${argument}"`, 'SyntaxError')
  const step = match[1] === '' || match[1] === '+' ? 1 : match[1] === '-' ? -1 : Number(match[1])
  const offset = match[2] === undefined ? 0 : Number(match[2])
  if (step === 0) return index === offset
  const n = (index - offset) / step
  return Number.isInteger(n) && n >= 0
}

const matches_compound = (element, compound) =>
  (compound.tag === null || compound.tag === '*' || element.localName === compound.tag) &&
  (compound.id === null || element.getAttribute('id') === compound.id) &&
  compound.classes.every((name) => element.classList.contains(name)) &&
  compound.attributes.every((attribute) => attribute_matches(element, attribute)) &&
  compound.pseudos.every((pseudo) => match_pseudo(element, pseudo))

const related_elements = (element, combinator) => {
  if (combinator === '>') return element.parentElement === null ? [] : [element.parentElement]
  if (combinator === '+') return element.previousElementSibling === null ? [] : [element.previousElementSibling]
  if (combinator === '~') return preceding_siblings(element)
  return ancestor_elements(element)
}

const ancestor_elements = (element) => {
  const found = []
  for (let node = element.parentElement; node !== null; node = node.parentElement) found.push(node)
  return found
}

const preceding_siblings = (element) => {
  const found = []
  for (let node = element.previousElementSibling; node !== null; node = node.previousElementSibling) found.push(node)
  return found
}

const matches_sequence = (element, parts, index) => {
  if (!matches_compound(element, parts[index].compound)) return false
  if (index === 0) return true
  const related = related_elements(element, parts[index].combinator)
  return related.some((node) => matches_sequence(node, parts, index - 1))
}

const dom_matches = (element, selector) => parse_selector(selector).some((parts) => matches_sequence(element, parts, parts.length - 1))

const walk_elements = (node, visit) => {
  for (const child of node.children) {
    visit(child)
    walk_elements(child, visit)
  }
}

const dom_query_all = (root, selector) => {
  const groups = parse_selector(selector)
  const found = []
  walk_elements(root, (element) => {
    if (groups.some((parts) => matches_sequence(element, parts, parts.length - 1))) found.push(element)
  })
  return found
}

const dom_query_first = (root, selector) => {
  const groups = parse_selector(selector)
  let found = null
  walk_elements(root, (element) => {
    if (found === null && groups.some((parts) => matches_sequence(element, parts, parts.length - 1))) found = element
  })
  return found
}

const dom_query_tag = (root, name) => {
  const tag = String(name).toLowerCase()
  const found = []
  walk_elements(root, (element) => {
    if (tag === '*' || element.localName === tag) found.push(element)
  })
  return found
}

const dom_query_id = (root, id) => {
  const wanted = String(id)
  let found = null
  walk_elements(root, (element) => {
    if (found === null && element.getAttribute('id') === wanted) found = element
  })
  return found
}

const dom_query_class = (root, names) => {
  const wanted = String(names).split(/\s+/).filter(Boolean)
  if (wanted.length === 0) return []
  const found = []
  walk_elements(root, (element) => {
    if (wanted.every((name) => element.classList.contains(name))) found.push(element)
  })
  return found
}
