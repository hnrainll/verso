import '/foliate-js/view.js'
import { Overlayer } from '/foliate-js/overlayer.js'
import { typographyCSS } from '/reader-typography.mjs'

const quietChapter = document.getElementById('quiet-chapter')
const quietProgress = document.getElementById('quiet-progress')
const barProgress = document.getElementById('bar-progress')
const bookTitleEl = document.getElementById('book-title')
const reader = document.getElementById('reader')
const panel = document.getElementById('panel')
const panelBody = document.getElementById('panel-body')
const scrim = document.getElementById('scrim')
const selectionTools = document.getElementById('selection-tools')
const appearancePopover = document.getElementById('appearance-popover')
const btnToc = document.getElementById('btn-toc')
const btnNotes = document.getElementById('btn-notes')
const btnAppearance = document.getElementById('btn-appearance')
const notesBadge = document.getElementById('notes-badge')
const tabToc = document.getElementById('tab-toc')
const tabNotes = document.getElementById('tab-notes')
const scrubber = document.getElementById('scrubber')
const scrubberFill = document.getElementById('scrubber-fill')
const scrubberThumb = document.getElementById('scrubber-thumb')
const navBack = document.getElementById('nav-back')
const navForward = document.getElementById('nav-forward')

const colors = ['#FFE066', '#86EFAC', '#93C5FD', '#F9A8D4', '#FCA5A5']
const GAP_PERCENT = 3
const defaultSettings = {
  fontSize: 18,
  lineHeight: 1.65,
  contentWidth: 760,
  verticalMargin: 26,
  letterSpacing: 0,
  paragraphSpacing: 1,
  fontFamily: 'original',
  theme: 'light',
  spread: 'auto',
}
const themePalette = {
  light: { bg: '#ffffff', ink: '#1d1d1f', link: '#0066cc' },
  sepia: { bg: '#f8f1e3', ink: '#3b2f23', link: '#9a5216' },
  gray:  { bg: '#49494c', ink: '#ededf0', link: '#8ec8ff' },
  dark:  { bg: '#161618', ink: '#e5e5ea', link: '#5ac8fa' },
}

let managed = false
let selfTestMode = false
let view
let panelKind = null
let currentTocHref = null
let currentSection = { current: 0, total: 1 }
let tocCache = null
let notesCache = null
let appliedRendererState = {
  css: null,
  maxInlineSize: null,
  maxColumnCount: null,
  gap: null,
  margin: null,
  animated: false,
}
let resizeRaf = 0
let lastSelection
let lastLocation
let pendingRelocate = null
let relocateTimer = null
let savedAnnotations = []
let annotationsByCfi = new Map()
let annotationsBySection = new Map()
let annotationSectionByCfi = new Map()
let unindexedAnnotations = new Map()
let settings = { ...defaultSettings }
let chromeVisible = false
let lastAnnotationClickAt = 0

const RELOCATE_DEBOUNCE_MS = 350

function flushRelocate() {
  if (relocateTimer !== null) {
    clearTimeout(relocateTimer)
    relocateTimer = null
  }
  if (pendingRelocate) {
    const payload = pendingRelocate
    pendingRelocate = null
    report('relocate', payload)
  }
}

function scheduleRelocate(payload) {
  pendingRelocate = payload
  if (relocateTimer !== null) clearTimeout(relocateTimer)
  relocateTimer = setTimeout(flushRelocate, RELOCATE_DEBOUNCE_MS)
}

window.addEventListener('pagehide', flushRelocate)
window.addEventListener('beforeunload', flushRelocate)
document.addEventListener('visibilitychange', () => {
  if (document.hidden) flushRelocate()
})

function resolveAnnotationSection(cfi) {
  try {
    const resolved = view?.resolveNavigation?.(cfi)
    return typeof resolved?.index === 'number' ? resolved.index : null
  } catch {
    return null
  }
}

function addAnnotationToIndex(annotation) {
  annotationsByCfi.set(annotation.cfi, annotation)
  const idx = resolveAnnotationSection(annotation.cfi)
  if (idx !== null) {
    let bucket = annotationsBySection.get(idx)
    if (!bucket) {
      bucket = new Map()
      annotationsBySection.set(idx, bucket)
    }
    bucket.set(annotation.cfi, annotation)
    annotationSectionByCfi.set(annotation.cfi, idx)
  } else {
    unindexedAnnotations.set(annotation.cfi, annotation)
  }
}

function removeAnnotationFromIndex(cfi) {
  annotationsByCfi.delete(cfi)
  const idx = annotationSectionByCfi.get(cfi)
  if (idx !== undefined) {
    annotationSectionByCfi.delete(cfi)
    const bucket = annotationsBySection.get(idx)
    if (bucket) {
      bucket.delete(cfi)
      if (!bucket.size) annotationsBySection.delete(idx)
    }
  }
  unindexedAnnotations.delete(cfi)
}

function rebuildAnnotationIndex() {
  annotationsByCfi = new Map()
  annotationsBySection = new Map()
  annotationSectionByCfi = new Map()
  unindexedAnnotations = new Map()
  for (const annotation of savedAnnotations) {
    addAnnotationToIndex(annotation)
  }
}

const report = (kind, detail = {}) => {
  const message = JSON.stringify({ kind, managed, ...detail })
  window.ipc?.postMessage(message)
  if (selfTestMode && message.length <= 2048) console.log('reader event:', message)
}

document.querySelector('.topbar').addEventListener('dblclick', event => {
  if (event.target.closest('button')) return
  report('window-double-click')
})

function setChromeVisible(visible) {
  chromeVisible = visible
  document.body.classList.toggle('chrome-visible', visible)
  if (!visible) closeAppearance()
}

function toggleChrome() {
  setChromeVisible(!chromeVisible)
}

function updateHistoryButtons() {
  navBack.disabled = !view?.history?.canGoBack
  navForward.disabled = !view?.history?.canGoForward
}

function updateNotesBadge() {
  notesBadge.textContent = savedAnnotations.length ? String(savedAnnotations.length) : ''
  tabNotes.textContent = savedAnnotations.length ? `高亮 (${savedAnnotations.length})` : '高亮'
}

function hideSelectionTools() {
  selectionTools.classList.remove('open')
}

function closeAppearance() {
  appearancePopover.classList.remove('open')
  btnAppearance.classList.remove('active')
}

function toggleAppearance() {
  const opening = !appearancePopover.classList.contains('open')
  if (opening) {
    setChromeVisible(true)
    closePanel()
    hideSelectionTools()
    appearancePopover.classList.add('open')
    btnAppearance.classList.add('active')
    syncAppearanceUI()
  } else {
    closeAppearance()
  }
}

function closePanel() {
  panel.classList.remove('open')
  scrim.classList.remove('open')
  btnToc.classList.remove('active')
  btnNotes.classList.remove('active')
  panelKind = null
}

function showPanel(kind) {
  if (panelKind === kind) {
    closePanel()
    return
  }
  closeAppearance()
  hideSelectionTools()
  panelKind = kind
  panel.classList.add('open')
  scrim.classList.add('open')
  btnToc.classList.toggle('active', kind === 'toc')
  btnNotes.classList.toggle('active', kind === 'notes')
  tabToc.classList.toggle('active', kind === 'toc')
  tabNotes.classList.toggle('active', kind === 'notes')
  renderPanel()
}

function getCoverTarget() {
  const landmark = view?.book?.landmarks?.find(item => item.type?.includes('cover'))
  if (landmark?.href) return landmark.href
  return 0
}

function buildTocCache() {
  const container = document.createElement('div')
  const buttonsByHref = new Map()
  let coverBtn = null
  const toc = view?.book?.toc || []
  const coverTarget = getCoverTarget()
  const hasCoverInToc = toc.some(item =>
    item.href === coverTarget || /封面|cover/i.test(item.label || '')
  )
  const frag = document.createDocumentFragment()
  if (view?.book?.sections?.length && !hasCoverInToc && !view?.isFixedLayout) {
    coverBtn = document.createElement('button')
    coverBtn.className = 'toc-item'
    coverBtn.textContent = '封面'
    coverBtn.onclick = () => {
      view?.goTo(coverTarget)
      closePanel()
      setChromeVisible(false)
    }
    frag.append(coverBtn)
  }
  if (!toc.length && !view?.book?.sections?.length) {
    const empty = document.createElement('div')
    empty.className = 'panel-empty'
    empty.textContent = '本书未提供目录。'
    frag.append(empty)
  } else {
    const addItems = (items, depth = 0) => {
      for (const item of items || []) {
        const button = document.createElement('button')
        button.className = 'toc-item'
        if (depth === 1) button.classList.add('nested')
        else if (depth >= 2) button.classList.add('deep')
        button.textContent = item.label?.trim() || item.href || '未命名章节'
        button.onclick = () => {
          view?.goTo(item.href)
          closePanel()
          setChromeVisible(false)
        }
        if (item.href && !buttonsByHref.has(item.href)) {
          buttonsByHref.set(item.href, button)
        }
        frag.append(button)
        addItems(item.subitems, depth + 1)
      }
    }
    addItems(toc)
  }
  container.append(frag)
  return { container, buttonsByHref, coverBtn, activeBtn: null }
}

function updateTocActive() {
  if (!tocCache) return
  const nextActive = currentTocHref
    ? tocCache.buttonsByHref.get(currentTocHref) || null
    : (currentSection?.current === 0 ? tocCache.coverBtn : null)
  if (tocCache.activeBtn === nextActive) return
  tocCache.activeBtn?.classList.remove('active')
  nextActive?.classList.add('active')
  tocCache.activeBtn = nextActive
}

function createNoteCard(annotation) {
  const card = document.createElement('div')
  card.className = 'note'
  card.style.setProperty('--note-color', annotation.color)

  const jump = document.createElement('button')
  jump.className = 'note-jump'
  jump.textContent = annotation.text || annotation.cfi
  jump.onclick = () => {
    view?.goTo(annotation.cfi)
    closePanel()
    setChromeVisible(false)
  }
  card.append(jump)

  const footer = document.createElement('div')
  footer.className = 'note-footer'

  const swatches = document.createElement('div')
  swatches.className = 'note-colors'
  const swatchesByColor = new Map()
  for (const color of colors) {
    const button = document.createElement('button')
    button.className = 'swatch-dot'
    if (annotation.color === color) button.classList.add('active')
    button.style.backgroundColor = color
    button.title = '更改高亮颜色'
    button.onclick = async () => {
      if (annotation.color === color) return
      annotation.color = color
      await view?.addAnnotation({ value: annotation.cfi, color, type: annotation.type })
      report('annotation-color', { cfi: annotation.cfi, color })
      updateNoteCardColor(annotation.cfi, color)
    }
    swatchesByColor.set(color, button)
    swatches.append(button)
  }
  footer.append(swatches)

  const remove = document.createElement('button')
  remove.className = 'note-remove'
  remove.dataset.deleteNote = '1'
  remove.textContent = '删除'
  remove.onclick = () => deleteHighlight(annotation.cfi)
  footer.append(remove)

  card.append(footer)
  return { card, swatchesByColor, activeColor: annotation.color }
}

function buildNotesCache() {
  const container = document.createElement('div')
  const cardsByCfi = new Map()
  const emptyEl = document.createElement('div')
  emptyEl.className = 'panel-empty'
  emptyEl.textContent = '暂无高亮。\n在书页中拖动选中文字即可添加高亮。'

  if (!savedAnnotations.length) {
    container.append(emptyEl)
  } else {
    const frag = document.createDocumentFragment()
    for (const annotation of savedAnnotations) {
      const entry = createNoteCard(annotation)
      cardsByCfi.set(annotation.cfi, entry)
      frag.append(entry.card)
    }
    container.append(frag)
  }
  return { container, cardsByCfi, emptyEl }
}

function updateNoteCardColor(cfi, color) {
  const entry = notesCache?.cardsByCfi.get(cfi)
  if (!entry) return
  entry.card.style.setProperty('--note-color', color)
  if (entry.activeColor !== color) {
    entry.swatchesByColor.get(entry.activeColor)?.classList.remove('active')
    entry.swatchesByColor.get(color)?.classList.add('active')
    entry.activeColor = color
  }
}

function appendNoteCard(annotation) {
  if (!notesCache) return
  if (notesCache.cardsByCfi.has(annotation.cfi)) {
    updateNoteCardColor(annotation.cfi, annotation.color)
    return
  }
  if (notesCache.emptyEl.parentNode === notesCache.container) {
    notesCache.emptyEl.remove()
  }
  const entry = createNoteCard(annotation)
  notesCache.cardsByCfi.set(annotation.cfi, entry)
  notesCache.container.append(entry.card)
}

function removeNoteCard(cfi) {
  if (!notesCache) return
  const entry = notesCache.cardsByCfi.get(cfi)
  if (!entry) return
  entry.card.remove()
  notesCache.cardsByCfi.delete(cfi)
  if (!notesCache.cardsByCfi.size) {
    notesCache.container.append(notesCache.emptyEl)
  }
}

function renderPanel() {
  if (panelKind === 'toc') {
    if (!tocCache) tocCache = buildTocCache()
    updateTocActive()
    if (panelBody.firstChild !== tocCache.container) {
      panelBody.replaceChildren(tocCache.container)
    }
  } else if (panelKind === 'notes') {
    if (!notesCache) notesCache = buildNotesCache()
    if (panelBody.firstChild !== notesCache.container) {
      panelBody.replaceChildren(notesCache.container)
    }
  } else {
    panelBody.replaceChildren()
  }
}

function showSelectionTools(doc, range, cfi, text) {
  lastSelection = { cfi, text }
  const existing = annotationsByCfi.get(cfi)
  selectionTools.replaceChildren()

  for (const color of colors) {
    const button = document.createElement('button')
    button.className = 'sel-swatch'
    button.dataset.swatch = color
    if (existing?.color === color) button.classList.add('active')
    button.style.backgroundColor = color
    button.title = '高亮文字'
    button.onmousedown = event => event.preventDefault()
    button.onclick = () => highlightSelection(color)
    selectionTools.append(button)
  }

  const divider = document.createElement('span')
  divider.className = 'sel-divider'
  selectionTools.append(divider)

  const copyBtn = document.createElement('button')
  copyBtn.className = 'sel-action'
  copyBtn.textContent = '复制'
  copyBtn.onmousedown = event => event.preventDefault()
  copyBtn.onclick = () => {
    navigator.clipboard?.writeText(text).catch(() => {})
    hideSelectionTools()
  }
  selectionTools.append(copyBtn)

  if (existing) {
    const remove = document.createElement('button')
    remove.className = 'sel-action danger'
    remove.textContent = '删除'
    remove.onmousedown = event => event.preventDefault()
    remove.onclick = () => deleteHighlight(cfi)
    selectionTools.append(remove)
  }

  const frame = doc.defaultView?.frameElement
  const frameRect = frame?.getBoundingClientRect()
  const rangeRect = range?.getBoundingClientRect()
  const rawX = (frameRect?.left || 0) + (rangeRect?.left || 0) + ((rangeRect?.width || 0) / 2)
  const topY = (frameRect?.top || 0) + (rangeRect?.top || 0) - 50
  const bottomY = (frameRect?.top || 0) + (rangeRect?.bottom || 0) + 10
  const pillWidth = existing ? 268 : 220
  const left = Math.max(12, Math.min(window.innerWidth - pillWidth - 12, rawX - pillWidth / 2))
  const top = topY >= 48 ? topY : Math.min(window.innerHeight - 54, bottomY)
  selectionTools.style.left = `${left}px`
  selectionTools.style.top = `${top}px`
  selectionTools.classList.add('open')
}

async function deleteHighlight(cfi) {
  await view?.deleteAnnotation({ value: cfi })
  savedAnnotations = savedAnnotations.filter(item => item.cfi !== cfi)
  removeAnnotationFromIndex(cfi)
  removeNoteCard(cfi)
  updateNotesBadge()
  report('annotation-delete', { cfi })
  hideSelectionTools()
}

async function highlightSelection(color = '#FFE066') {
  if (!view || !lastSelection?.cfi) {
    report('highlight-error', { message: '请先在书页里选中文字' })
    return
  }
  try {
    if (!colors.includes(color)) return
    const existing = annotationsByCfi.get(lastSelection.cfi)
    await view.addAnnotation({
      value: lastSelection.cfi,
      color,
      type: existing?.type || 'highlight',
    })
    if (existing) {
      existing.color = color
      updateNoteCardColor(existing.cfi, color)
      report('annotation-color', { cfi: existing.cfi, color })
    } else {
      const added = {
        cfi: lastSelection.cfi,
        color,
        type: 'highlight',
        text: lastSelection.text,
      }
      savedAnnotations.push(added)
      addAnnotationToIndex(added)
      appendNoteCard(added)
      report('highlight', { ...lastSelection, color })
    }
    updateNotesBadge()
    hideSelectionTools()
  } catch (error) {
    report('highlight-error', { message: String(error) })
  }
}

function getActiveColumns() {
  if (settings.spread === 'none') return 1
  return window.innerWidth < window.innerHeight ? 1 : 2
}

function getMinContentWidth() {
  return getActiveColumns() === 2 ? 360 : 440
}

function getMaxContentWidth() {
  const cols = getActiveColumns()
  const viewport = reader.clientWidth || window.innerWidth
  const gapPx = viewport * (GAP_PERCENT / 100)
  const maxFitting = Math.floor((viewport - gapPx) / cols)
  return Math.max(getMinContentWidth(), Math.min(1600, maxFitting))
}

function getEffectiveContentWidth() {
  return Math.max(getMinContentWidth(), Math.min(getMaxContentWidth(), Math.round(settings.contentWidth)))
}

function getMaxVerticalMargin() {
  const viewportH = reader.clientHeight || window.innerHeight
  return Math.max(12, Math.min(140, Math.floor((viewportH - 220) / 2)))
}

function getEffectiveVerticalMargin() {
  return Math.max(12, Math.min(getMaxVerticalMargin(), Math.round(settings.verticalMargin)))
}

function syncAppearanceUI() {
  const minW = getMinContentWidth()
  const maxW = getMaxContentWidth()
  const effW = getEffectiveContentWidth()
  const maxM = getMaxVerticalMargin()
  const effM = getEffectiveVerticalMargin()

  document.getElementById('val-font-size').textContent = `${Math.round(settings.fontSize)}px`
  document.getElementById('val-line-height').textContent = settings.lineHeight.toFixed(2)
  document.getElementById('val-content-width').textContent = `${effW}px`
  document.getElementById('val-vertical-margin').textContent = `${effM}px`
  document.getElementById('val-letter-spacing').textContent = `${settings.letterSpacing.toFixed(2)}em`
  document.getElementById('val-para-spacing').textContent = `${settings.paragraphSpacing.toFixed(1)}em`

  document.getElementById('set-font-dec').disabled = settings.fontSize <= 12
  document.getElementById('set-font-inc').disabled = settings.fontSize >= 32
  document.getElementById('set-line-dec').disabled = settings.lineHeight <= 1.2
  document.getElementById('set-line-inc').disabled = settings.lineHeight >= 2.4
  document.getElementById('set-width-dec').disabled = effW <= minW
  document.getElementById('set-width-inc').disabled = effW >= maxW
  document.getElementById('set-margin-dec').disabled = effM <= 12
  document.getElementById('set-margin-inc').disabled = effM >= maxM
  document.getElementById('set-letter-dec').disabled = settings.letterSpacing <= 0
  document.getElementById('set-letter-inc').disabled = settings.letterSpacing >= 0.1
  document.getElementById('set-para-dec').disabled = settings.paragraphSpacing <= 0.5
  document.getElementById('set-para-inc').disabled = settings.paragraphSpacing >= 2.4

  const originalTypography = settings.fontFamily === 'original'
  if (originalTypography) {
    for (const name of ['font', 'line', 'letter', 'para']) {
      for (const direction of ['dec', 'inc']) {
        document.getElementById(`set-${name}-${direction}`).disabled = true
      }
    }
  }

  for (const card of document.querySelectorAll('[data-theme-opt]')) {
    card.classList.toggle('active', card.dataset.themeOpt === settings.theme)
  }
  for (const btn of document.querySelectorAll('[data-font-opt]')) {
    btn.classList.toggle('active', btn.dataset.fontOpt === settings.fontFamily)
  }
  document.getElementById('installed-fonts').value = settings.fontFamily.startsWith('local:')
    ? settings.fontFamily : ''
  for (const btn of document.querySelectorAll('[data-spread-opt]')) {
    btn.classList.toggle('active', btn.dataset.spreadOpt === settings.spread)
  }
}

window.addEventListener('resize', () => {
  if (resizeRaf) return
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0
    if (appearancePopover.classList.contains('open')) {
      syncAppearanceUI()
    }
    if (view?.renderer && !view.isFixedLayout) {
      const nextMargin = `${getEffectiveVerticalMargin()}px`
      if (nextMargin !== appliedRendererState.margin) {
        appliedRendererState.margin = nextMargin
        view.renderer.setAttribute?.('margin', nextMargin)
      }
    }
  })
})

function applySettings(next, persist = false) {
  settings = { ...settings, ...next }
  if (!themePalette[settings.theme]) settings.theme = 'light'
  document.documentElement.dataset.theme = settings.theme
  if (appearancePopover.classList.contains('open')) {
    syncAppearanceUI()
  }

  if (view?.renderer && !view.isFixedLayout) {
    const palette = themePalette[settings.theme]
    const css = `html, body {
      background-color: ${palette.bg} !important;
      color: ${palette.ink} !important;
      -webkit-text-size-adjust: none;
      text-size-adjust: none;
    }
    a:any-link { color: ${palette.link} !important; }
    ${typographyCSS(settings)}`
    if (css !== appliedRendererState.css) {
      appliedRendererState.css = css
      view.renderer.setStyles?.(css)
    }
    const nextWidth = `${Math.round(settings.contentWidth)}px`
    if (nextWidth !== appliedRendererState.maxInlineSize) {
      appliedRendererState.maxInlineSize = nextWidth
      view.renderer.setAttribute?.('max-inline-size', nextWidth)
    }
    const nextCols = settings.spread === 'none' ? '1' : '2'
    if (nextCols !== appliedRendererState.maxColumnCount) {
      appliedRendererState.maxColumnCount = nextCols
      view.renderer.setAttribute?.('max-column-count', nextCols)
    }
    const nextGap = `${GAP_PERCENT}%`
    if (nextGap !== appliedRendererState.gap) {
      appliedRendererState.gap = nextGap
      view.renderer.setAttribute?.('gap', nextGap)
    }
    const nextMargin = `${getEffectiveVerticalMargin()}px`
    if (nextMargin !== appliedRendererState.margin) {
      appliedRendererState.margin = nextMargin
      view.renderer.setAttribute?.('margin', nextMargin)
    }
    if (!appliedRendererState.animated) {
      appliedRendererState.animated = true
      view.renderer.setAttribute?.('animated', '')
    }
  }

  if (persist) report('settings', { settings })
}
window.applyReaderSettings = next => applySettings(next, false)

function updateSetting(patch) {
  applySettings(patch, true)
}

function isEditableTarget(target) {
  if (!target || !target.tagName) return false
  const tag = target.tagName.toLowerCase()
  return tag === 'input' || tag === 'textarea' || target.isContentEditable
}

function handleKeydown(event) {
  if (event.key === 'Escape') {
    if (appearancePopover.classList.contains('open')) {
      closeAppearance()
    } else if (panel.classList.contains('open')) {
      closePanel()
    } else if (selectionTools.classList.contains('open')) {
      hideSelectionTools()
    } else if (chromeVisible) {
      setChromeVisible(false)
    }
    return
  }
  if (event.metaKey || event.ctrlKey || event.altKey) return
  if (isEditableTarget(event.target)) return

  if (event.key === 'ArrowLeft' || event.key === 'PageUp' || event.key === 'ArrowUp') {
    event.preventDefault()
    hideSelectionTools()
    view?.goLeft()
  } else if (event.key === 'ArrowRight' || event.key === 'PageDown' || event.key === 'ArrowDown') {
    event.preventDefault()
    hideSelectionTools()
    view?.goRight()
  } else if (event.key === ' ') {
    event.preventDefault()
    hideSelectionTools()
    if (event.shiftKey) view?.goLeft()
    else view?.goRight()
  }
}
window.addEventListener('keydown', handleKeydown, true)

// Scrubber interaction
let scrubbing = false
function scrubToClientX(clientX, commit) {
  const rect = scrubber.getBoundingClientRect()
  const frac = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)))
  scrubberFill.style.width = `${frac * 100}%`
  scrubberThumb.style.left = `${frac * 100}%`
  if (commit) view?.goToFraction(frac)
}
scrubber.addEventListener('mousedown', event => {
  scrubbing = true
  scrubber.classList.add('dragging')
  scrubToClientX(event.clientX, false)
})
window.addEventListener('mousemove', event => {
  if (scrubbing) scrubToClientX(event.clientX, false)
})
window.addEventListener('mouseup', event => {
  if (!scrubbing) return
  scrubbing = false
  scrubber.classList.remove('dragging')
  scrubToClientX(event.clientX, true)
})

// Click empty margin outside iframe also toggles chrome
reader.addEventListener('click', event => {
  if (event.target === reader) {
    if (appearancePopover.classList.contains('open')) {
      closeAppearance()
    } else {
      toggleChrome()
    }
  }
})

// Top & bottom bar controls
btnToc.onclick = () => showPanel('toc')
btnNotes.onclick = () => showPanel('notes')
btnAppearance.onclick = toggleAppearance
document.getElementById('btn-history').onclick = () => report('show-history')
document.getElementById('btn-open').onclick = () => report('open-file')
document.getElementById('btn-hide-chrome').onclick = () => setChromeVisible(false)
document.getElementById('btn-close-panel').onclick = closePanel
tabToc.onclick = () => { if (panelKind !== 'toc') showPanel('toc') }
tabNotes.onclick = () => { if (panelKind !== 'notes') showPanel('notes') }
scrim.onclick = closePanel

document.getElementById('nav-prev').onclick = () => { hideSelectionTools(); view?.goLeft() }
document.getElementById('nav-next').onclick = () => { hideSelectionTools(); view?.goRight() }
document.getElementById('nav-prev-section').onclick = () => {
  hideSelectionTools()
  view?.goTo(Math.max(0, (currentSection.current || 0) - 1))
}
document.getElementById('nav-next-section').onclick = () => {
  hideSelectionTools()
  const maxIdx = Math.max(0, (currentSection.total || 1) - 1)
  view?.goTo(Math.min(maxIdx, (currentSection.current || 0) + 1))
}
navBack.onclick = () => view?.history?.back()
navForward.onclick = () => view?.history?.forward()

document.addEventListener('mousedown', event => {
  if (appearancePopover.classList.contains('open')
    && !appearancePopover.contains(event.target)
    && !btnAppearance.contains(event.target)) {
    closeAppearance()
  }
})

// Appearance controls
document.getElementById('set-font-dec').onclick = () =>
  updateSetting({ fontSize: Math.max(12, settings.fontSize - 1) })
document.getElementById('set-font-inc').onclick = () =>
  updateSetting({ fontSize: Math.min(32, settings.fontSize + 1) })
document.getElementById('set-line-dec').onclick = () =>
  updateSetting({ lineHeight: Math.max(1.2, +(settings.lineHeight - 0.1).toFixed(2)) })
document.getElementById('set-line-inc').onclick = () =>
  updateSetting({ lineHeight: Math.min(2.4, +(settings.lineHeight + 0.1).toFixed(2)) })
document.getElementById('set-width-dec').onclick = () => {
  const minW = getMinContentWidth()
  const current = getEffectiveContentWidth()
  if (current <= minW) return
  updateSetting({ contentWidth: Math.max(minW, current - 40) })
}
document.getElementById('set-width-inc').onclick = () => {
  const maxW = getMaxContentWidth()
  const current = getEffectiveContentWidth()
  if (current >= maxW) return
  updateSetting({ contentWidth: Math.min(maxW, current + 40) })
}
document.getElementById('set-margin-dec').onclick = () => {
  const current = getEffectiveVerticalMargin()
  if (current <= 12) return
  updateSetting({ verticalMargin: Math.max(12, current - 6) })
}
document.getElementById('set-margin-inc').onclick = () => {
  const maxM = getMaxVerticalMargin()
  const current = getEffectiveVerticalMargin()
  if (current >= maxM) return
  updateSetting({ verticalMargin: Math.min(maxM, current + 6) })
}
document.getElementById('set-letter-dec').onclick = () =>
  updateSetting({ letterSpacing: Math.max(0, +(settings.letterSpacing - 0.01).toFixed(2)) })
document.getElementById('set-letter-inc').onclick = () =>
  updateSetting({ letterSpacing: Math.min(0.1, +(settings.letterSpacing + 0.01).toFixed(2)) })
document.getElementById('set-para-dec').onclick = () =>
  updateSetting({ paragraphSpacing: Math.max(0.5, +(settings.paragraphSpacing - 0.1).toFixed(1)) })
document.getElementById('set-para-inc').onclick = () =>
  updateSetting({ paragraphSpacing: Math.min(2.4, +(settings.paragraphSpacing + 0.1).toFixed(1)) })
document.getElementById('btn-reset-settings').onclick = () =>
  updateSetting({ ...defaultSettings })

for (const card of document.querySelectorAll('[data-theme-opt]')) {
  card.onclick = () => updateSetting({ theme: card.dataset.themeOpt })
}
for (const btn of document.querySelectorAll('[data-font-opt]')) {
  btn.onclick = () => updateSetting({ fontFamily: btn.dataset.fontOpt })
}
document.getElementById('installed-fonts').onchange = event => {
  if (event.target.value) updateSetting({ fontFamily: event.target.value })
}

function populateInstalledFonts(families, selected) {
  const select = document.getElementById('installed-fonts')
  select.replaceChildren(new Option('选择已安装字体…', ''))
  const names = new Set(families || [])
  if (selected?.startsWith('local:')) names.add(selected.slice(6))
  for (const name of [...names].sort((a, b) => a.localeCompare(b))) {
    const label = (families || []).includes(name) ? name : `${name}（不可用，将使用替代字体）`
    select.add(new Option(label, `local:${name}`))
  }
}
for (const btn of document.querySelectorAll('[data-spread-opt]')) {
  btn.onclick = () => updateSetting({ spread: btn.dataset.spreadOpt })
}

async function runTypographySelfTest(doc) {
  const previous = { ...settings }
  const probe = doc.createElement('div')
  probe.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none'
  probe.innerHTML = '<span style="font-family:Georgia;font-size:12px">Aa</span>'
    + '<span style="font-family:Arial;font-size:30px">Bb</span>'
  doc.body.append(probe)
  const samples = [...probe.children]
  const measure = element => {
    const css = doc.defaultView.getComputedStyle(element)
    return { font: css.fontFamily, size: css.fontSize, line: css.lineHeight }
  }
  const settle = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  const textElement = element => element && (doc.createTreeWalker(element,
    NodeFilter.SHOW_TEXT, { acceptNode: node => node.textContent.trim()
      ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT }).nextNode()?.parentElement || element)
  try {
    applySettings({ fontFamily: 'original' })
    await settle()
    const original = samples.map(measure)
    const paragraph = textElement(doc.querySelector('p'))
    const headingContainer = doc.querySelector('h1, h2, h3')
    const heading = textElement(headingContainer)
    const styledText = [...doc.querySelectorAll('p [style*="font-family"]')]
      .filter(element => element.textContent.trim()
        && !element.closest('small, sub, sup, code, pre, svg, math, [role="doc-noteref"]'))
      .slice(0, 64)
    const snapshot = () => ({ paragraph: paragraph && measure(paragraph), heading: heading && measure(heading),
      styledText: [...new Map(styledText.map(element => {
        const value = measure(element)
        return [JSON.stringify(value), value]
      })).values()] })
    const bookOriginal = snapshot()
    if (original[0].font === original[1].font || original[0].size === original[1].size)
      throw new Error('原版模式未保留混合字体探针')

    const local = [...document.getElementById('installed-fonts').options]
      .find(option => option.value === 'local:PingFang SC')
      || [...document.getElementById('installed-fonts').options].find(option => option.value.startsWith('local:'))
    if (!local) throw new Error('已安装字体列表为空')
    for (const fontFamily of ['serif', 'sans-serif', local.value]) {
      for (const fontSize of [18, 24]) {
        applySettings({ fontFamily, fontSize })
        await settle()
        const base = measure(doc.body)
        for (const sample of [...samples, ...styledText, ...(paragraph ? [paragraph] : [])]) {
          const actual = measure(sample)
          if (actual.font !== base.font || actual.size !== `${fontSize}px`)
            throw new Error(`字体覆盖失败：${fontFamily} ${JSON.stringify(actual)}`)
        }
        if (heading) {
          const expected = { H1: 2, H2: 1.5, H3: 1.25 }[headingContainer.tagName.toUpperCase()]
          if (parseFloat(measure(heading).size) !== fontSize * expected)
            throw new Error('标题层级未保留')
        }
        report('self-test-typography', {
          fontFamily, fontSize, paragraph: paragraph && measure(paragraph), heading: heading && measure(heading),
          styledTextCount: styledText.length,
        })
      }
    }
    applySettings({ fontFamily: 'original' })
    await settle()
    if (JSON.stringify(samples.map(measure)) !== JSON.stringify(original))
      throw new Error('原版混合字体未恢复')
    if (JSON.stringify(snapshot()) !== JSON.stringify(bookOriginal)) throw new Error('书籍原版排版未恢复')
    report('self-test-typography-original', { ...bookOriginal, mixedFonts: original, restored: true })
  } finally {
    probe.remove()
    applySettings(previous)
    await settle()
  }
}

async function runSelfTest() {
  try {
    const toc = view.book?.toc || []
    showPanel('toc')
    const tocCount = panelBody.querySelectorAll('.toc-item').length
    if (toc.length < 2 || tocCount < 2) throw new Error('目录未载入')
    await view.goTo(toc[1].href)
    closePanel()

    const content = view.renderer.getContents().find(item => item.doc?.querySelector('p'))
    if (!content) throw new Error('章节内容未载入')
    await runTypographySelfTest(content.doc)
    const paragraph = content.doc.querySelector('p')
    const textNode = content.doc.createTreeWalker(paragraph, NodeFilter.SHOW_TEXT).nextNode()
    if (!textNode || !textNode.textContent) throw new Error('无法选取章节文字')
    const range = content.doc.createRange()
    range.setStart(textNode, 0)
    range.setEnd(textNode, Math.min(3, textNode.textContent.length))
    const cfi = view.getCFI(content.index, range)
    showSelectionTools(content.doc, range, cfi, range.toString())
    if (!selectionTools.classList.contains('open')) throw new Error('选字工具未显示')
    await highlightSelection('#86EFAC')
    if (savedAnnotations.find(item => item.cfi === cfi)?.color !== '#86EFAC')
      throw new Error('高亮创建失败')

    showSelectionTools(content.doc, range, cfi, range.toString())
    await selectionTools.querySelector('[data-swatch="#93C5FD"]').onclick()
    if (savedAnnotations.find(item => item.cfi === cfi)?.color !== '#93C5FD')
      throw new Error('高亮改色失败')
    showPanel('notes')
    const remove = panelBody.querySelector('[data-delete-note]')
    if (!remove) throw new Error('高亮列表未显示删除按钮')
    await remove.onclick()
    if (savedAnnotations.some(item => item.cfi === cfi)) throw new Error('高亮删除失败')
    closePanel()
    await view.goTo(0)
    const coverDoc = view.renderer.getContents()[0]?.doc
    const coverImg = coverDoc?.querySelector('img')
    if (!coverImg) throw new Error('封面图片元素未生成')
    if (!coverImg.complete) {
      await new Promise((resolve, reject) => {
        coverImg.onload = resolve
        coverImg.onerror = () => reject(new Error('封面图片加载失败'))
      })
    }
    if (!coverImg.naturalWidth || !coverImg.naturalHeight) {
      throw new Error('封面图片尺寸为空')
    }
    report('self-test-complete', {
      tocCount,
      cfi,
      coverSize: [coverImg.naturalWidth, coverImg.naturalHeight],
    })
  } catch (error) {
    report('self-test-error', { message: String(error) })
  }
}

function formatMetaText(value) {
  if (!value) return ''
  if (typeof value === 'string') return value.trim()
  if (typeof value === 'object') {
    const first = Object.values(value).find(v => typeof v === 'string' && v.trim())
    return first ? first.trim() : ''
  }
  return ''
}

function formatMetaAuthor(value) {
  if (!value) return ''
  const list = Array.isArray(value) ? value : [value]
  return list
    .map(item => (typeof item === 'string' ? item.trim() : formatMetaText(item?.name)))
    .filter(Boolean)
    .join(', ')
}

function blobToBase64(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const result = typeof reader.result === 'string' ? reader.result : ''
      const idx = result.indexOf(',')
      resolve(idx >= 0 ? result.slice(idx + 1) : '')
    }
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(blob)
  })
}

async function syncBookMetadata(file, session) {
  try {
    const rawTitle = formatMetaText(view?.book?.metadata?.title)
    const metaTitle = rawTitle && rawTitle !== file.name ? rawTitle : ''
    const metaAuthor = formatMetaAuthor(view?.book?.metadata?.author)
    if (metaTitle) {
      bookTitleEl.textContent = metaTitle
      document.title = metaTitle
    }
    if (!managed) return

    const payload = {}
    if (metaTitle && metaTitle !== (session?.title || '')) payload.title = metaTitle
    if (metaAuthor && metaAuthor !== (session?.author || '')) payload.author = metaAuthor

    if (!session?.hasCover && typeof view?.book?.getCover === 'function') {
      const coverBlob = await view.book.getCover()
      if (
        coverBlob
        && coverBlob.size > 0
        && coverBlob.size <= 5 * 1024 * 1024
        && !(coverBlob.type || '').toLowerCase().includes('svg')
      ) {
        const coverBase64 = await blobToBase64(coverBlob)
        if (coverBase64) payload.coverBase64 = coverBase64
      }
    }

    if (payload.title || payload.author || payload.coverBase64) {
      report('metadata', payload)
    }
  } catch (error) {
    console.warn('同步元数据失败', error)
  }
}

async function open(file, session = null) {
  flushRelocate()
  view?.close?.()
  reader.replaceChildren()
  view = document.createElement('foliate-view')
  reader.append(view)
  quietChapter.textContent = ''
  quietProgress.textContent = ''
  barProgress.textContent = ''
  lastSelection = undefined
  lastLocation = undefined
  tocCache = null
  notesCache = null
  appliedRendererState = {
    css: null,
    maxInlineSize: null,
    maxColumnCount: null,
    gap: null,
    margin: null,
    animated: false,
  }
  managed = session !== null
  selfTestMode = Boolean(session?.selfTest)
  savedAnnotations = session?.annotations || []
  annotationsByCfi = new Map()
  annotationsBySection = new Map()
  annotationSectionByCfi = new Map()
  unindexedAnnotations = new Map()
  updateNotesBadge()
  const displayTitle = session?.title || file.name
  bookTitleEl.textContent = displayTitle
  document.title = displayTitle
  setChromeVisible(false)
  closePanel()
  closeAppearance()
  hideSelectionTools()
  try {
    await view.open(file)
    view.book?.transformTarget?.addEventListener('load', event => {
      if (event.detail?.isScript) event.detail.allow = false
    })
    rebuildAnnotationIndex()
    syncBookMetadata(file, session)
    view.history.addEventListener('index-change', updateHistoryButtons)
    updateHistoryButtons()
    populateInstalledFonts(session?.fontFamilies, session?.settings?.fontFamily)
    applySettings(session?.settings || {}, false)
    view.addEventListener('draw-annotation', event => {
      const { draw, annotation } = event.detail
      draw(annotation.type === 'underline' ? Overlayer.underline : Overlayer.highlight,
        { color: annotation.color })
    })
    view.addEventListener('show-annotation', event => {
      lastAnnotationClickAt = performance.now()
      const annotation = annotationsByCfi.get(event.detail.value)
      if (annotation) showSelectionTools(event.detail.range.startContainer.ownerDocument,
        event.detail.range, annotation.cfi, annotation.text || '')
    })
    view.addEventListener('relocate', event => {
      const { fraction, cfi, tocItem, location: loc, section } = event.detail
      const chapter = tocItem?.label?.trim() || null
      currentTocHref = tocItem?.href || null
      if (section) currentSection = section
      if (panelKind === 'toc') updateTocActive()
      const pct = Math.round((fraction || 0) * 100)
      const pageLabel = loc?.total > 0 ? `${loc.current + 1} / ${loc.total}` : `${pct}%`
      quietChapter.textContent = chapter || displayTitle
      quietProgress.textContent = pageLabel
      barProgress.textContent = pageLabel
      if (!scrubbing) {
        scrubberFill.style.width = `${(fraction || 0) * 100}%`
        scrubberThumb.style.left = `${(fraction || 0) * 100}%`
      }
      updateHistoryButtons()
      const location = JSON.stringify({ fraction, cfi, chapter })
      if (location === lastLocation) return
      lastLocation = location
      scheduleRelocate({ fraction, cfi, chapter })
    })
    view.addEventListener('load', event => {
      const { doc, index } = event.detail
      // Normalize Calibre/EPUB SVG-wrapped cover images into standard <img>
      // so WebKit always renders them cleanly with correct aspect ratio.
      const svgs = doc.body?.querySelectorAll('svg') || []
      for (const svg of svgs) {
        const images = svg.querySelectorAll('image')
        for (const image of images) {
          const xlink = image.getAttributeNS('http://www.w3.org/1999/xlink', 'href')
          if (xlink && !image.getAttribute('href')) {
            image.setAttribute('href', xlink)
          }
        }
        if (images.length === 1 && !doc.body.textContent.trim() && svgs.length === 1) {
          const src = images[0].getAttribute('href')
            || images[0].getAttributeNS('http://www.w3.org/1999/xlink', 'href')
          if (src) {
            const img = doc.createElement('img')
            img.src = src
            img.alt = 'Cover'
            const maxH = svg.style.maxHeight || '100vh'
            img.style.cssText = `display:block;margin:0 auto;max-width:100%;max-height:${maxH};width:auto;height:auto;object-fit:contain;`
            svg.replaceWith(img)
          }
        }
      }
      const sectionAnnotations = annotationsBySection.get(index)
      if (sectionAnnotations?.size) {
        for (const annotation of sectionAnnotations.values()) {
          view.addAnnotation({ value: annotation.cfi, color: annotation.color, type: annotation.type })
            .catch(error => console.warn('无法恢复高亮', error))
        }
      }
      if (unindexedAnnotations.size) {
        for (const annotation of unindexedAnnotations.values()) {
          view.addAnnotation({ value: annotation.cfi, color: annotation.color, type: annotation.type })
            .catch(error => console.warn('无法恢复高亮', error))
        }
      }
      let downX = 0
      let downY = 0
      let downButton = -1
      doc.addEventListener('mousedown', event => {
        downX = event.clientX
        downY = event.clientY
        downButton = event.button
      })
      doc.addEventListener('mouseup', event => {
        const selection = doc.getSelection()
        if (selection && !selection.isCollapsed && selection.rangeCount) {
          const text = selection.toString().trim()
          if (text) {
            const cfi = view.getCFI(index, selection.getRangeAt(0))
            showSelectionTools(doc, selection.getRangeAt(0), cfi, text)
            report('selection', { text, cfi })
            return
          }
        }
        const wasSelectionOpen = selectionTools.classList.contains('open')
        hideSelectionTools()

        if (downButton !== 0) return
        if (Math.hypot(event.clientX - downX, event.clientY - downY) > 6) return
        if (event.target?.closest?.('a[href], button, input, textarea, select, video, audio')) return

        setTimeout(() => {
          if (performance.now() - lastAnnotationClickAt < 120) return
          if (appearancePopover.classList.contains('open')) {
            closeAppearance()
            return
          }
          if (wasSelectionOpen) return
          toggleChrome()
        }, 0)
      })
      doc.addEventListener('keydown', handleKeydown, true)
    })
    const location = session?.location
    try {
      if (location) {
        await view.init({ lastLocation: location, showTextStart: false })
      } else {
        await view.goTo(getCoverTarget())
      }
    } catch (error) {
      console.warn('无法恢复阅读位置，从封面打开', error)
      await view.goTo(getCoverTarget())
    }
    if (savedAnnotations.length) {
      report('annotations-restored', { count: savedAnnotations.length })
    }
    report('opened', { name: file.name })
    window.focus()
    if (session?.selfTest) {
      await runSelfTest()
      flushRelocate()
    }
    if (panelKind) renderPanel()
  } catch (error) {
    quietChapter.textContent = '打开失败：' + error.message
    report('error', { message: String(error) })
  }
}

window.readerFromRust = command => {
  if (command === 'next') { hideSelectionTools(); view?.goRight() }
  if (command === 'previous') { hideSelectionTools(); view?.goLeft() }
  if (command === 'highlight') highlightSelection()
  if (command === 'toc' || command === 'notes') showPanel(command)
  if (command === 'appearance') toggleAppearance()
  report('rust-command', { command })
}
report('ready')

const MAX_BOOK_BYTES = 512 * 1024 * 1024

const sessionResponse = await fetch('session.json')
const session = sessionResponse.ok ? await sessionResponse.json() : null
const response = await fetch('book')
if (response.ok) {
  const declaredLen = Number(response.headers.get('content-length') || 0)
  if (declaredLen > MAX_BOOK_BYTES) {
    quietChapter.textContent = '打开失败：电子书文件超出大小限制'
    report('error', { message: 'Book file exceeds size limit' })
  } else {
    const blob = await response.blob()
    if (blob.size > MAX_BOOK_BYTES) {
      quietChapter.textContent = '打开失败：电子书文件超出大小限制'
      report('error', { message: 'Book file exceeds size limit' })
    } else {
      const fileName = session?.fileName || 'book.epub'
      const mimeType = session?.mimeType || response.headers.get('content-type') || 'application/epub+zip'
      open(new File([blob], fileName, { type: mimeType }), session)
    }
  }
}
