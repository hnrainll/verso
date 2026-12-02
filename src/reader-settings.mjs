export const factorySettings = Object.freeze({
  fontFamily: 'original', textSize: { mode: 'scale', value: 100 },
  lineHeight: 'original', letterSpacing: 'original', paragraphSpacing: 'original',
  pageColors: 'theme', contentWidth: 760, verticalMargin: 26, spread: 'double', theme: 'light',
})
export const publisherPatch = Object.freeze({ fontFamily: 'original', textSize: { mode: 'scale', value: 100 },
  lineHeight: 'original', letterSpacing: 'original', paragraphSpacing: 'original', pageColors: 'original' })
export const resolveSettings = (defaults, overrides) => {
  const settings = { ...defaults, ...overrides }
  if (settings.spread === 'auto') settings.spread = 'double'
  return settings
}

const node = (tag, text, className) => {
  const el = document.createElement(tag)
  if (text) el.textContent = text
  if (className) el.className = className
  return el
}

export function createSettingsPanel(root, { defaultsMode, fonts, onPatch, onTheme = theme => onPatch({ theme }) }) {
  const controls = new Map()
  let state
  let group = root
  const title = node('h2', defaultsMode ? '阅读默认' : '阅读设置', 'settings-title')
  const note = node('p', defaultsMode ? '仅影响跟随默认的项目。更改会自动保存。' : '调整仅用于当前书籍，并自动保存。', 'settings-note')
  const message = node('p', '', 'settings-note')
  message.setAttribute('role', 'status')
  const heading = node('header', '', 'settings-heading')
  heading.append(title, note, message)
  root.replaceChildren(heading)
  const status = (key, row) => {
    if (!defaultsMode && key !== 'theme') {
      const source = node('span', '', 'settings-source')
      const reset = node('button', '↶', 'settings-inherit')
      reset.type = 'button'
      reset.title = '跟随阅读默认'
      reset.setAttribute('aria-label', `${row.dataset.label}：跟随阅读默认`)
      reset.onclick = () => onPatch({ [key]: null })
      row.append(source, reset)
      return (value, inherited) => { source.textContent = inherited ? '跟随默认' : '本书设置'; reset.disabled = inherited }
    }
    return () => {}
  }
  const row = (label, key) => {
    const el = node('div', '', 'settings-row')
    el.dataset.label = label
    el.dataset.key = key
    const caption = node('label', label)
    caption.htmlFor = `setting-${key}`
    el.append(caption)
    group.append(el)
    return el
  }
  const section = text => {
    const block = node('section', '', 'settings-block')
    group = node('div', '', 'settings-group')
    block.append(node('h3', text, 'settings-section'), group)
    root.append(block)
  }
  function select(label, key, options) {
    const el = row(label, key)
    const input = node('select')
    input.id = `setting-${key}`
    for (const [value, label] of options) input.add(new Option(label, value))
    input.onchange = () => onPatch({ [key]: input.value })
    el.append(input)
    const updateStatus = status(key, el)
    controls.set(key, (value, inherited) => {
      if (![...input.options].some(option => option.value === value))
        input.add(new Option(`${value.replace(/^local:/, '')}（不可用，使用替代字体）`, value))
      input.value = value
      updateStatus(value, inherited)
    })
  }
  const makeNumber = (id, min, max, step, label) => {
    const input = node('input')
    Object.assign(input, { type: 'number', id, min: String(min), max: String(max), step: String(step) })
    input.setAttribute('aria-label', label)
    return input
  }
  function stepper(input, label) {
    const box = node('div', '', 'settings-stepper')
    const minus = node('button', '−')
    const plus = node('button', '+')
    minus.type = plus.type = 'button'
    minus.setAttribute('aria-label', `减小${label}`)
    plus.setAttribute('aria-label', `增大${label}`)
    const step = direction => {
      if (direction < 0) input.stepDown(); else input.stepUp()
      input.dispatchEvent(new Event('change'))
    }
    minus.onclick = () => step(-1)
    plus.onclick = () => step(1)
    box.append(minus, input, plus)
    return { box, update: () => { minus.disabled = +input.value <= +input.min; plus.disabled = +input.value >= +input.max } }
  }
  function number(label, key, min, max, step, initial, unit, original = false) {
    const el = row(label, key)
    const group = node('div', '', 'settings-value')
    const mode = original ? node('select') : null
    const input = makeNumber(`setting-${key}`, min, max, step, label)
    if (mode) {
      mode.add(new Option('原书', 'original')); mode.add(new Option('自定义', 'custom'))
      mode.setAttribute('aria-label', `${label}模式`)
      mode.onchange = () => onPatch({ [key]: mode.value === 'original' ? 'original' : initial })
      group.append(mode)
    }
    const slider = node('input', '', 'settings-range')
    Object.assign(slider, {type:'range', min:String(min), max:String(max), step:String(step)})
    slider.setAttribute('aria-label', `${label}滑块`)
    let pending = null
    const commit = () => { clearTimeout(pending); pending = null; onPatch({ [key]: Number(input.value) }) }
    input.onchange = () => {
      if (input.value === '' || !input.checkValidity()) { render(state); return }
      commit()
    }
    slider.oninput = () => {
      input.value = slider.value
      if (pending === null) pending = setTimeout(commit, 60)
    }
    slider.onchange = () => { input.value = slider.value; commit() }
    group.append(slider, input, node('span', unit, 'settings-unit')); el.append(group)
    const updateStatus = status(key, el)
    controls.set(key, (value, inherited) => {
      if (mode) mode.value = value === 'original' ? 'original' : 'custom'
      input.hidden = slider.hidden = value === 'original'
      slider.value = value === 'original' ? initial : value
      group.lastChild.hidden = value === 'original'
      input.value = value === 'original' ? initial : value
      updateStatus(value, inherited)
    })
  }
  section('文字')
  select('字体', 'fontFamily', [['original', '原书字体'], ['serif', '宋体'], ['sans-serif', '黑体'],
    ...[...new Set(fonts || [])].sort((a, b) => a.localeCompare(b)).map(font => [`local:${font}`, font])])
  const sizeRow = row('文字大小', 'textSize')
  const sizeGroup = node('div', '', 'settings-value')
  const sizeMode = node('select')
  sizeMode.add(new Option('按原书比例', 'scale')); sizeMode.add(new Option('统一正文', 'absolute'))
  sizeMode.setAttribute('aria-label', '文字大小模式')
  const sizeInput = makeNumber('setting-textSize', 50, 250, 5, '文字大小')
  const sizeUnit = node('span', '%', 'settings-unit')
  sizeMode.onchange = () => onPatch({ textSize: { mode: sizeMode.value, value: sizeMode.value === 'scale' ? 100 : 18 } })
  sizeInput.onchange = () => {
    if (sizeInput.value === '' || !sizeInput.checkValidity()) { render(state); return }
    onPatch({ textSize: { mode: sizeMode.value, value: Number(sizeInput.value) } })
  }
  const sizeStepper = stepper(sizeInput, '文字大小')
  sizeGroup.append(sizeMode, sizeStepper.box, sizeUnit); sizeRow.append(sizeGroup)
  const sizeStatus = status('textSize', sizeRow)
  controls.set('textSize', (value, inherited) => {
    const scale = value.mode === 'scale'
    sizeMode.value = value.mode
    Object.assign(sizeInput, { min: scale ? '50' : '12', max: scale ? '250' : '40', step: scale ? '5' : '1', value: value.value })
    sizeUnit.textContent = scale ? '%' : 'px'
    sizeStepper.update()
    sizeStatus(value, inherited)
  })
  section('排版')
  number('行距', 'lineHeight', 1, 3, 0.05, 1.65, '倍', true)
  number('段距', 'paragraphSpacing', 0, 3, 0.1, 1, 'em', true)
  number('字距', 'letterSpacing', 0, 0.2, 0.01, 0, 'em', true)
  select('书页配色', 'pageColors', [['theme', '跟随阅读主题'], ['original', '原书配色']])
  section('页面布局')
  number('页宽', 'contentWidth', 360, 1600, 1, 760, 'px')
  number('上下边距', 'verticalMargin', 12, 140, 1, 26, 'px')
  const layoutRow = row('布局', 'spread')
  const layout = node('div', '', 'settings-layout')
  layout.id = 'setting-spread'
  layout.setAttribute('role', 'group')
  layout.setAttribute('aria-label', '页面布局')
  const layouts = [['none', '单页', '<rect x="4" y="2" width="8" height="12" rx="1"/>'],
    ['double', '双页', '<rect x="1" y="2" width="14" height="12" rx="1"/><path d="M8 2v12"/>']]
  for (const [value, label, path] of layouts) {
    const button = node('button')
    button.type = 'button'; button.dataset.value = value; button.title = value === 'double' ? '双页（窗口较窄时显示单页）' : label
    button.setAttribute('aria-label', label)
    button.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true">${path}</svg>`
    button.append(document.createTextNode(label))
    button.onclick = () => onPatch({ spread: value })
    layout.append(button)
  }
  layoutRow.append(layout)
  const layoutStatus = status('spread', layoutRow)
  controls.set('spread', (value, inherited) => {
    for (const button of layout.children) button.setAttribute('aria-pressed', String(button.dataset.value === (value === 'auto' ? 'double' : value)))
    layoutStatus(value, inherited)
  })
  section('阅读主题')
  group.parentElement.classList.add('settings-theme-block')
  if (!defaultsMode) group.parentElement.querySelector('h3').append(node('span', '所有窗口', 'settings-theme-scope'))
  const themeRow = row('阅读主题', 'theme')
  const themes = node('div', '', 'settings-themes')
  themes.id = 'setting-theme'
  themes.setAttribute('role', 'group'); themes.setAttribute('aria-label', '阅读主题（应用于全部阅读窗口）')
  for (const [value, label] of [['light', '纸白'], ['sepia', '暖纸'], ['gray', '柔灰'], ['dark', '夜间']]) {
    const button = node('button', '', `settings-theme preview-${value}`)
    button.type = 'button'; button.dataset.value = value; button.title = `${label} · 应用于全部阅读窗口`
    button.append(node('span', '永', 'settings-theme-preview'), node('span', label))
    button.onclick = () => onTheme(value)
    themes.append(button)
  }
  themeRow.append(themes)
  controls.set('theme', value => {
    for (const button of themes.children) button.setAttribute('aria-pressed', String(button.dataset.value === value))
  })
  let advanced
  if (!defaultsMode) {
    advanced = node('details', '', 'settings-advanced')
    advanced.append(node('summary', '高级排版'))
    const content = node('div', '', 'settings-group')
    for (const key of ['letterSpacing', 'pageColors', 'contentWidth', 'verticalMargin']) {
      content.append(root.querySelector(`[data-key="${key}"]`))
    }
    advanced.append(content)
    root.append(advanced)
  }
  const actions = node('div', '', 'settings-actions')
  const reset = node('button', defaultsMode ? '恢复初始默认值' : '本书全部跟随默认')
  reset.onclick = () => onPatch(defaultsMode ? { ...factorySettings } : Object.fromEntries(
    Object.keys(factorySettings).filter(key => key !== 'theme').map(key => [key, null])))
  actions.append(reset)
  if (!defaultsMode) {
    const original = node('button', '使用原书样式')
    original.onclick = () => onPatch({ ...publisherPatch })
    actions.append(original)
  }
  root.append(actions)
  const fixedNote = node('p', '固定版式保留原始版面，不支持文字重排。', 'settings-note')
  fixedNote.hidden = true
  root.append(fixedNote)
  function render(next) {
    state = next
    for (const [key, update] of controls) {
      update(next.effective[key], !Object.hasOwn(next.overrides, key))
      const el = root.querySelector(`[data-key="${key}"]`)
      const fixed = next.fixedLayout && key !== 'theme'
      el.hidden = Boolean(fixed)
    }
    fixedNote.hidden = !next.fixedLayout
    for (const block of root.querySelectorAll('.settings-block')) block.hidden = Boolean(next.fixedLayout && !defaultsMode && !block.classList.contains('settings-theme-block'))
    actions.hidden = Boolean(next.fixedLayout && !defaultsMode)
    if (advanced) advanced.hidden = Boolean(next.fixedLayout)
  }
  return { render, error: text => { message.textContent = text }, saved: () => { message.textContent = '' } }
}
