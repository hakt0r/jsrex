document.documentElement.classList.add('js')

const TAGLINES = [
  'The Deno dino is the appetizer.',
  'No package.json. No node_modules. No crime scene.',
  'One CQ drain, one batch, one effect flush.',
  'TypeScript? Not even once.',
  'The kernel talks to JS in batches.',
  'Rust and V8 underneath, plain ESM on top.',
]

const noop = () => {}
const the_error = (error) => error

const copy_text = async (text) => {
  const clipboard = navigator.clipboard
  if (clipboard && clipboard.writeText) {
    const written = await clipboard.writeText(text).catch(the_error)
    if (!(written instanceof Error)) return
  }
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.opacity = '0'
  document.body.appendChild(area)
  area.select()
  document.execCommand('copy')
  area.remove()
}

const flash_copy = (button) => {
  const label = button.textContent
  button.textContent = 'copied'
  button.classList.add('is-copied')
  setTimeout(() => {
    button.textContent = label
    button.classList.remove('is-copied')
  }, 1200)
}

const copy_source = (button) => {
  if (button.hasAttribute('data-copy')) return button.getAttribute('data-copy')
  const selector = button.getAttribute('data-copy-target')
  const node = selector === null ? null : document.querySelector(selector)
  return node === null ? '' : node.textContent.trim()
}

const handle_copy = (event) => {
  const target = event.target instanceof Element ? event.target : null
  if (target === null) return
  const button = target.closest('[data-copy], [data-copy-target]')
  if (button === null) return
  copy_text(copy_source(button)).then(() => flash_copy(button)).catch(noop)
}

const cycle_tagline = () => {
  const pitch = document.querySelector('#pitch')
  if (pitch === null) return
  const current = TAGLINES.indexOf(pitch.textContent.trim())
  pitch.textContent = TAGLINES[(current + 1) % TAGLINES.length]
}

const init_dino = () => {
  const button = document.querySelector('#dino')
  if (button === null) return
  button.disabled = false
  button.addEventListener('click', cycle_tagline)
}

const select_tab = (tabs, name, focus) => {
  tabs.forEach((tab) => {
    const active = tab.getAttribute('data-code-tab') === name
    tab.classList.toggle('is-active', active)
    tab.setAttribute('aria-selected', active ? 'true' : 'false')
    tab.setAttribute('tabindex', active ? '0' : '-1')
    if (active && focus === true) tab.focus()
    const panel = document.getElementById(tab.getAttribute('aria-controls'))
    if (panel !== null) panel.hidden = !active
  })
}

const bind_tabs = (tablist) => {
  const tabs = [...tablist.querySelectorAll('[data-code-tab]')]
  if (tabs.length === 0) return
  const names = tabs.map((tab) => tab.getAttribute('data-code-tab'))
  const select = (name, focus) => select_tab(tabs, name, focus)
  tabs.forEach((tab, at) => {
    tab.addEventListener('click', () => select(names[at]))
    tab.addEventListener('keydown', (event) => {
      const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
      if (event.key === 'Home') return select(names[0], true)
      if (event.key === 'End') return select(names[names.length - 1], true)
      if (step === 0) return
      event.preventDefault()
      select(names[(at + step + names.length) % names.length], true)
    })
  })
  select(names[0])
}

const init_site = () => {
  init_dino()
  document.addEventListener('click', handle_copy)
  document.querySelectorAll('.code-tabs').forEach(bind_tabs)
}

init_site()
