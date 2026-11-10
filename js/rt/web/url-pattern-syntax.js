// URLPattern pattern-string engine: tokenizer, constructor-string parser, part
// parser, and part-list -> regexp/pattern-string generators, per the WHATWG URL
// Pattern Standard. Pure data in, pure data out; the URL-dependent pieces
// (canonicalization, `URLPatternInit` processing, matching) live in
// `url-pattern.js`. Indices are UTF-16 code units, not code points; patterns are
// ASCII in practice, so the two coincide.
function urlPatternSyntax() {
  const DEFAULT_OPTIONS = { delimiter: '', prefix: '' }
  const HOSTNAME_OPTIONS = { delimiter: '.', prefix: '' }
  const PATHNAME_OPTIONS = { delimiter: '/', prefix: '/' }
  const COMPONENT_NAMES = ['protocol', 'username', 'password', 'hostname', 'port', 'pathname', 'search', 'hash']
  const SPECIAL_SCHEMES = ['ftp', 'file', 'http', 'https', 'ws', 'wss']
  const FULL_WILDCARD = '.*'
  const ID_START = /[$_\p{ID_Start}]/u
  const ID_PART = /[$\u200C\u200D\p{ID_Continue}]/u
  const REGEXP_SPECIALS = new Set(['.', '+', '*', '?', '^', '$', '{', '}', '(', ')', '[', ']', '|', '/', '\\'])
  const PATTERN_SPECIALS = new Set(['+', '*', '?', ':', '{', '}', '(', ')', '\\'])
  const MODIFIERS = { 'zero-or-more': '*', optional: '?', 'one-or-more': '+' }
  const AUTHORITY_STATES = new Set(['protocol', 'authority', 'username', 'password'])
  const PATH_STATES = new Set(['port', 'pathname', 'search', 'hash'])
  const SPECIAL_STATES = new Set(['protocol', 'authority', 'username', 'password', 'hostname', 'port'])
  const SEARCH_STATES = new Set(['protocol', 'authority', 'username', 'password', 'hostname', 'port', 'pathname'])

  const isValidNameCodePoint = (character, first) => character !== undefined && (first ? ID_START : ID_PART).test(character)
  const escapeRegexp = (text) => [...text].map((c) => (REGEXP_SPECIALS.has(c) ? '\\' + c : c)).join('')
  const escapePatternString = (text) => [...text].map((c) => (PATTERN_SPECIALS.has(c) ? '\\' + c : c)).join('')
  const segmentWildcardRegexp = (options) => `[^${escapeRegexp(options.delimiter)}]+?`
  const modifierString = (modifier) => MODIFIERS[modifier] ?? ''
  const isDigitName = (name) => name.length > 0 && name[0] >= '0' && name[0] <= '9'
  const lastCodePoint = (text) => [...text].pop()

  function tokenize(input, policy) {
    const tokens = []
    let index = 0
    let next = 0
    let point = 0
    const add = (type, nextPos, valuePos, valueLen) => {
      tokens.push({ type, index, value: input.slice(valuePos, valuePos + valueLen) })
      index = nextPos
    }
    const addDefault = (type) => add(type, next, index, next - index)
    const trouble = (nextPos, valuePos) => {
      if (policy === 'strict') throw new TypeError('Invalid URL pattern')
      add('invalid-char', nextPos, valuePos, nextPos - valuePos)
    }
    const scanName = () => {
      const start = next
      let position = start
      while (position < input.length) {
        next = position
        point = input.charCodeAt(next)
        next++
        if (!isValidNameCodePoint(String.fromCodePoint(point), position === start)) break
        position = next
      }
      if (position <= start) trouble(start, index)
      else add('name', position, start, position - start)
    }
    const scanRegexp = () => {
      let depth = 1
      const start = next
      let position = start
      let failed = false
      while (position < input.length) {
        next = position
        point = input.charCodeAt(next)
        next++
        if (point > 0x7f || (position === start && point === 0x3f)) { failed = true; break }
        if (point === 0x5c) {
          if (position === input.length - 1) { failed = true; break }
          point = input.charCodeAt(next)
          next++
          if (point > 0x7f) { failed = true; break }
          position = next
          continue
        }
        if (point === 0x29) {
          depth--
          if (depth === 0) { position = next; break }
        } else if (point === 0x28) {
          depth++
          if (position === input.length - 1) { failed = true; break }
          const temporary = next
          point = input.charCodeAt(next)
          next++
          if (point !== 0x3f) { failed = true; break }
          next = temporary
        }
        position = next
      }
      if (failed) trouble(start, index)
      else if (depth !== 0 || position - start - 1 === 0) trouble(start, index)
      else add('regexp', position, start, position - start - 1)
    }
    while (index < input.length) {
      next = index
      point = input.charCodeAt(next)
      next++
      if (point === 0x2a) addDefault('asterisk')
      else if (point === 0x2b || point === 0x3f) addDefault('other-modifier')
      else if (point === 0x5c) {
        if (index === input.length - 1) trouble(next, index)
        else { const escaped = next; point = input.charCodeAt(next); next++; add('escaped-char', next, escaped, next - escaped) }
      } else if (point === 0x7b) addDefault('open')
      else if (point === 0x7d) addDefault('close')
      else if (point === 0x3a) scanName()
      else if (point === 0x28) scanRegexp()
      else addDefault('char')
    }
    add('end', index, index, 0)
    return tokens
  }

  function parseConstructorString(input, specialSchemeFlag) {
    const tokens = tokenize(input, 'lenient')
    const p = { result: {}, componentStart: 0, tokenIndex: 0, tokenIncrement: 1, groupDepth: 0, ipv6: 0, special: false, state: 'init' }
    const safeToken = (index) => (index < tokens.length ? tokens[index] : tokens[tokens.length - 1])
    const componentString = () => input.slice(safeToken(p.componentStart).index, tokens[p.tokenIndex].index)
    const isNonSpecial = (index, value) => {
      const token = safeToken(index)
      return token.value === value && (token.type === 'char' || token.type === 'escaped-char' || token.type === 'invalid-char')
    }
    const isProtocolSuffix = () => isNonSpecial(p.tokenIndex, ':')
    const isPathnameStart = () => isNonSpecial(p.tokenIndex, '/')
    const isIdentityTerminator = () => isNonSpecial(p.tokenIndex, '@')
    const isHashPrefix = () => isNonSpecial(p.tokenIndex, '#')
    const isSearchPrefix = () => {
      if (isNonSpecial(p.tokenIndex, '?')) return true
      if (safeToken(p.tokenIndex).value !== '?') return false
      if (p.tokenIndex - 1 < 0) return true
      const token = safeToken(p.tokenIndex - 1)
      return !(token.type === 'name' || token.type === 'regexp' || token.type === 'close' || token.type === 'asterisk')
    }
    const nextIsAuthoritySlashes = () => isNonSpecial(p.tokenIndex + 1, '/') && isNonSpecial(p.tokenIndex + 2, '/')
    const rewind = () => { p.tokenIndex = p.componentStart; p.tokenIncrement = 0 }
    const rewindAndSetState = (state) => { rewind(); p.state = state }
    const changeState = (newState, skip) => {
      const before = p.state
      if (before !== 'init' && before !== 'authority' && before !== 'done') p.result[before] = componentString()
      if (before !== 'init' && newState !== 'done') {
        if (AUTHORITY_STATES.has(before) && PATH_STATES.has(newState) && !('hostname' in p.result)) p.result.hostname = ''
        if (SPECIAL_STATES.has(before) && (newState === 'search' || newState === 'hash') && !('pathname' in p.result)) p.result.pathname = p.special ? '/' : ''
        if (SEARCH_STATES.has(before) && newState === 'hash' && !('search' in p.result)) p.result.search = ''
      }
      p.state = newState
      p.tokenIndex += skip
      p.componentStart = p.tokenIndex
      p.tokenIncrement = 0
    }
    const step = () => {
      if (p.state === 'init') { if (isProtocolSuffix()) rewindAndSetState('protocol'); return }
      if (p.state === 'protocol') {
        if (!isProtocolSuffix()) return
        p.special = specialSchemeFlag(componentString())
        if (nextIsAuthoritySlashes()) { changeState('authority', 3); return }
        changeState(p.special ? 'authority' : 'pathname', 1)
        return
      }
      if (p.state === 'authority') {
        if (isIdentityTerminator()) rewindAndSetState('username')
        else if (isPathnameStart() || isSearchPrefix() || isHashPrefix()) rewindAndSetState('hostname')
        return
      }
      if (p.state === 'username') {
        if (isProtocolSuffix()) changeState('password', 1)
        else if (isIdentityTerminator()) changeState('hostname', 1)
        return
      }
      if (p.state === 'password') { if (isIdentityTerminator()) changeState('hostname', 1); return }
      if (p.state === 'hostname') {
        if (isNonSpecial(p.tokenIndex, '[')) p.ipv6++
        else if (isNonSpecial(p.tokenIndex, ']')) p.ipv6--
        else if (isProtocolSuffix() && p.ipv6 === 0) changeState('port', 1)
        else if (isPathnameStart()) changeState('pathname', 0)
        else if (isSearchPrefix()) changeState('search', 1)
        else if (isHashPrefix()) changeState('hash', 1)
        return
      }
      if (p.state === 'port') {
        if (isPathnameStart()) changeState('pathname', 0)
        else if (isSearchPrefix()) changeState('search', 1)
        else if (isHashPrefix()) changeState('hash', 1)
        return
      }
      if (p.state === 'pathname') {
        if (isSearchPrefix()) changeState('search', 1)
        else if (isHashPrefix()) changeState('hash', 1)
        return
      }
      if (p.state === 'search' && isHashPrefix()) changeState('hash', 1)
    }
    while (p.tokenIndex < tokens.length) {
      p.tokenIncrement = 1
      if (tokens[p.tokenIndex].type === 'end') {
        if (p.state === 'init') {
          rewind()
          if (isHashPrefix()) changeState('hash', 1)
          else if (isSearchPrefix()) changeState('search', 1)
          else changeState('pathname', 0)
          p.tokenIndex += p.tokenIncrement
          continue
        }
        if (p.state === 'authority') { rewindAndSetState('hostname'); p.tokenIndex += p.tokenIncrement; continue }
        changeState('done', 0)
        break
      }
      if (tokens[p.tokenIndex].type === 'open') { p.groupDepth++; p.tokenIndex += p.tokenIncrement; continue }
      if (p.groupDepth > 0) {
        if (tokens[p.tokenIndex].type === 'close') p.groupDepth--
        else { p.tokenIndex += p.tokenIncrement; continue }
      }
      step()
      p.tokenIndex += p.tokenIncrement
    }
    if ('hostname' in p.result && !('port' in p.result)) p.result.port = ''
    return p.result
  }

  function parsePatternString(input, options, encode) {
    const p = { tokens: tokenize(input, 'strict'), options, encode, segment: segmentWildcardRegexp(options), parts: [], pending: '', index: 0, nextName: 0 }
    const consume = (type) => {
      if (p.tokens[p.index].type !== type) return null
      p.index++
      return p.tokens[p.index - 1]
    }
    const consumeModifier = () => consume('other-modifier') ?? consume('asterisk')
    const consumeRegexpOrWildcard = (name) => consume('regexp') ?? (name === null ? consume('asterisk') : null)
    const consumeText = () => {
      let text = ''
      for (;;) {
        const token = consume('char') ?? consume('escaped-char')
        if (token === null) return text
        text += token.value
      }
    }
    const maybeAddPart = () => {
      if (p.pending === '') return
      p.parts.push({ type: 'fixed-text', value: p.encode(p.pending), modifier: 'none', name: '', prefix: '', suffix: '' })
      p.pending = ''
    }
    const addPart = (prefix, nameToken, groupToken, suffix, modifierToken) => {
      let modifier = 'none'
      if (modifierToken !== null) {
        if (modifierToken.value === '?') modifier = 'optional'
        else if (modifierToken.value === '*') modifier = 'zero-or-more'
        else if (modifierToken.value === '+') modifier = 'one-or-more'
      }
      if (nameToken === null && groupToken === null && modifier === 'none') { p.pending += prefix; return }
      maybeAddPart()
      if (nameToken === null && groupToken === null) {
        if (prefix !== '') p.parts.push({ type: 'fixed-text', value: p.encode(prefix), modifier, name: '', prefix: '', suffix: '' })
        return
      }
      let value = groupToken === null ? p.segment : groupToken.type === 'asterisk' ? FULL_WILDCARD : groupToken.value
      let type = 'regexp'
      if (value === p.segment) { type = 'segment-wildcard'; value = '' }
      else if (value === FULL_WILDCARD) { type = 'full-wildcard'; value = '' }
      let name = ''
      if (nameToken !== null) name = nameToken.value
      else if (groupToken !== null) { name = String(p.nextName); p.nextName++ }
      if (p.parts.some((part) => part.name === name)) throw new TypeError('Duplicate group name')
      p.parts.push({ type, value, modifier, name, prefix: p.encode(prefix), suffix: p.encode(suffix) })
    }
    while (p.index < p.tokens.length) {
      const charToken = consume('char')
      const nameToken = consume('name')
      const groupToken = consumeRegexpOrWildcard(nameToken)
      if (nameToken !== null || groupToken !== null) {
        let prefix = charToken === null ? '' : charToken.value
        if (prefix !== '' && prefix !== options.prefix) { p.pending += prefix; prefix = '' }
        maybeAddPart()
        addPart(prefix, nameToken, groupToken, '', consumeModifier())
        continue
      }
      const fixedToken = charToken ?? consume('escaped-char')
      if (fixedToken !== null) { p.pending += fixedToken.value; continue }
      if (consume('open') !== null) {
        const prefix = consumeText()
        const innerName = consume('name')
        const innerGroup = consumeRegexpOrWildcard(innerName)
        const suffix = consumeText()
        if (consume('close') === null) throw new TypeError('Missing closing brace')
        addPart(prefix, innerName, innerGroup, suffix, consumeModifier())
        continue
      }
      maybeAddPart()
      if (consume('end') === null) throw new TypeError('Invalid URL pattern')
    }
    return p.parts
  }

  function generateRegexp(parts, options) {
    let result = '^'
    const names = []
    for (const part of parts) {
      if (part.type === 'fixed-text') {
        result += part.modifier === 'none' ? escapeRegexp(part.value) : `(?:${escapeRegexp(part.value)})${modifierString(part.modifier)}`
        continue
      }
      names.push(part.name)
      const value = part.type === 'segment-wildcard' ? segmentWildcardRegexp(options) : part.type === 'full-wildcard' ? FULL_WILDCARD : part.value
      if (part.prefix === '' && part.suffix === '') {
        result += part.modifier === 'none' || part.modifier === 'optional'
          ? `(${value})${modifierString(part.modifier)}`
          : `((?:${value})${modifierString(part.modifier)})`
      } else if (part.modifier === 'none' || part.modifier === 'optional') {
        result += `(?:${escapeRegexp(part.prefix)}(${value})${escapeRegexp(part.suffix)})${modifierString(part.modifier)}`
      } else {
        const prefix = escapeRegexp(part.prefix)
        const suffix = escapeRegexp(part.suffix)
        result += `(?:${prefix}((?:${value})(?:${suffix}${prefix}(?:${value}))*)${suffix})`
        if (part.modifier === 'zero-or-more') result += '?'
      }
    }
    return { source: result + '$', names }
  }

  function generatePatternString(parts, options) {
    let result = ''
    for (let index = 0; index < parts.length; index++) {
      const part = parts[index]
      const previous = index > 0 ? parts[index - 1] : null
      const next = index < parts.length - 1 ? parts[index + 1] : null
      if (part.type === 'fixed-text') {
        result += part.modifier === 'none' ? escapePatternString(part.value) : `{${escapePatternString(part.value)}}${modifierString(part.modifier)}`
        continue
      }
      const custom = !isDigitName(part.name)
      let grouping = part.suffix !== '' || (part.prefix !== '' && part.prefix !== options.prefix)
      if (!grouping && custom && part.type === 'segment-wildcard' && part.modifier === 'none' && next !== null && next.prefix === '' && next.suffix === '') {
        grouping = next.type === 'fixed-text' ? isValidNameCodePoint([...next.value][0], false) : isDigitName(next.name)
      }
      if (!grouping && part.prefix === '' && previous !== null && previous.type === 'fixed-text' && lastCodePoint(previous.value) === options.prefix) grouping = true
      if (grouping) result += '{'
      result += escapePatternString(part.prefix)
      if (custom) result += ':' + part.name
      if (part.type === 'regexp') result += `(${part.value})`
      else if (part.type === 'segment-wildcard' && !custom) result += `(${segmentWildcardRegexp(options)})`
      else if (part.type === 'full-wildcard') {
        const bare = !custom && (previous === null || previous.type === 'fixed-text' || previous.modifier !== 'none' || grouping || part.prefix !== '')
        result += bare ? '*' : `(${FULL_WILDCARD})`
      }
      if (part.type === 'segment-wildcard' && custom && part.suffix !== '' && isValidNameCodePoint([...part.suffix][0], false)) result += '\\'
      result += escapePatternString(part.suffix)
      if (grouping) result += '}'
      result += modifierString(part.modifier)
    }
    return result
  }

  return {
    DEFAULT_OPTIONS, HOSTNAME_OPTIONS, PATHNAME_OPTIONS, COMPONENT_NAMES, SPECIAL_SCHEMES, FULL_WILDCARD,
    escapePatternString, segmentWildcardRegexp, modifierString, parseConstructorString, parsePatternString,
    generateRegexp, generatePatternString,
  }
}
