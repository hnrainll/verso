// Quote a font family as a single CSS string, including unusual installed names.
export const cssString = value => `"${Array.from(value, char =>
  `\\${char.codePointAt(0).toString(16)} `).join('')}"`

export function typographyCSS(settings) {
  if (settings.fontFamily === 'original') return ''
  const family = settings.fontFamily.startsWith('local:')
    ? `${cssString(settings.fontFamily.slice(6))}, serif`
    : settings.fontFamily === 'serif'
      ? '"New York", Georgia, "Songti SC", "STSong", serif'
      : '-apple-system, "SF Pro Text", "PingFang SC", sans-serif'
  // Reset publisher sizes on wrappers too: nested em values must not compound.
  // Semantic elements then restore the hierarchy independently of publisher CSS.
  const scope = ':root:root:root'
  return `
    ${scope}, ${scope} body {
      font-family: ${family} !important;
      font-size: ${settings.fontSize}px !important;
      line-height: ${settings.lineHeight} !important;
      letter-spacing: ${settings.letterSpacing}em !important;
    }
    ${scope} body :not(svg, svg *, math, math *) {
      font-family: inherit !important;
      font-size: inherit !important;
      line-height: inherit !important;
      letter-spacing: inherit !important;
    }
    ${[2, 1.5, 1.25, 1.125, 1, 1].map((scale, i) =>
      `${scope} body h${i + 1} { font-size: ${scale}rem !important; }`).join('\n')}
    ${scope} body :is(small, sub, sup, [role="doc-noteref"]) {
      font-size: 0.75em !important;
      line-height: normal !important;
    }
    ${scope} body :is(pre, code, kbd, samp) { font-family: monospace !important; }
    ${scope} body :is(p, li, blockquote) {
      margin-bottom: ${settings.paragraphSpacing}em !important;
    }
  `
}
