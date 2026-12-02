// Each document keeps its own untouched publisher metrics and inline declarations.
// Restore only properties we own, so paginator layout and annotation styles survive.
const documents = new WeakMap()
const properties = ['font-size', 'font-family', 'line-height', 'letter-spacing', 'margin-bottom', 'color', 'background-color']
const graphics = 'svg, svg *, math, math *'
const specialFonts = 'pre, code, kbd, samp, [class*="icon"], [class*="symbol"]'
const smallText = 'small, sub, sup, [role="doc-noteref"], [epub\\:type="noteref"]'

export const cssString = value => `"${Array.from(value, char =>
  `\\${char.codePointAt(0).toString(16)} `).join('')}"`

function capture(doc) {
  const weights = new Map()
  const elements = [doc.documentElement, ...doc.documentElement.querySelectorAll('*')]
    .filter(el => !el.matches(graphics) && !['HEAD', 'STYLE', 'SCRIPT', 'LINK', 'META', 'TITLE'].includes(el.tagName.toUpperCase()))
  const entries = elements.map(el => {
    const css = doc.defaultView.getComputedStyle(el)
    const size = parseFloat(css.fontSize)
    const directText = [...el.childNodes].filter(node => node.nodeType === 3).map(node => node.textContent.trim()).join('')
    if (directText && el.closest('p, li, blockquote, td') && !el.closest(`h1,h2,h3,h4,h5,h6,${smallText},${specialFonts}`)
      && Number.isFinite(size) && size > 0) weights.set(size, (weights.get(size) || 0) + directText.length)
    return { el, size, line: css.lineHeight, background: css.backgroundColor, hadStyle: el.hasAttribute('style'),
      original: properties.map(key => [key, el.style.getPropertyValue(key), el.style.getPropertyPriority(key)]) }
  })
  const baseline = [...weights].sort((a, b) => b[1] - a[1])[0]?.[0]
    || parseFloat(doc.defaultView.getComputedStyle(doc.body).fontSize) || 16
  return { entries, baseline, signature: null }
}

export function restoreTypography(doc) {
  const state = documents.get(doc)
  if (!state) return
  for (const { el, original, hadStyle } of state.entries) {
    for (const [key, value, priority] of original) {
      if (value) el.style.setProperty(key, value, priority)
      else el.style.removeProperty(key)
    }
    if (!hadStyle && !el.style.cssText) el.removeAttribute('style')
  }
  state.signature = null
}

export function applyTypography(doc, settings, palette) {
  if (!doc.body) return
  let state = documents.get(doc)
  if (!state) { state = capture(doc); documents.set(doc, state) }
  const signature = JSON.stringify([settings.fontFamily, settings.textSize, settings.lineHeight,
    settings.letterSpacing, settings.paragraphSpacing, settings.pageColors, palette])
  if (signature === state.signature) return state
  restoreTypography(doc)
  const textSize = settings.textSize || { mode: 'scale', value: 100 }
  const factor = textSize.mode === 'absolute' ? textSize.value / state.baseline : textSize.value / 100
  const family = settings.fontFamily === 'original' ? null
    : settings.fontFamily.startsWith('local:') ? `${cssString(settings.fontFamily.slice(6))}, serif`
      : settings.fontFamily === 'serif' ? '"New York", Georgia, "Songti SC", "STSong", serif'
        : '-apple-system, "SF Pro Text", "PingFang SC", sans-serif'
  for (const { el, size, line, background } of state.entries) {
    const set = (key, value) => el.style.setProperty(key, String(value), 'important')
    if (factor !== 1 && Number.isFinite(size) && size > 0) set('font-size', `${size * factor}px`)
    const special = el.closest(specialFonts)
    const small = el.closest(smallText)
    if (family && !special) set('font-family', family)
    if (settings.lineHeight !== 'original' && !special && !small) set('line-height', settings.lineHeight)
    else if (factor !== 1 && line !== 'normal' && Number.isFinite(parseFloat(line))) set('line-height', `${parseFloat(line) * factor}px`)
    if (settings.letterSpacing !== 'original' && !special) set('letter-spacing', `${settings.letterSpacing}em`)
    if (settings.paragraphSpacing !== 'original' && el.matches('p, li, blockquote')) set('margin-bottom', `${settings.paragraphSpacing}em`)
    if (settings.pageColors === 'theme' && palette) {
      set('color', el.matches('a, a *') ? palette.link : palette.ink)
      if (el === doc.documentElement || el === doc.body || !['rgba(0, 0, 0, 0)', 'transparent'].includes(background))
        set('background-color', palette.bg)
    }
  }
  state.signature = signature
  return { ...state, factor }
}
