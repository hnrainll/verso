import assert from 'node:assert/strict'
import { test } from 'node:test'
import { existsSync, mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { cssString, typographyCSS } from '../../src/reader-typography.mjs'

const settings = {
  fontFamily: 'serif', fontSize: 18, lineHeight: 1.65,
  letterSpacing: 0.02, paragraphSpacing: 1,
}

test('font names remain one CSS string even with CSS or HTML delimiters', () => {
  const name = '字体"; color:red; } </style>\\\n'
  const escaped = cssString(name)
  assert.equal(escaped.slice(1, -1).replace(/\\([0-9a-f]+) /g,
    (_, hex) => String.fromCodePoint(parseInt(hex, 16))), name)
  assert.ok(!escaped.includes('</style>'))
  assert.equal(typographyCSS({ ...settings, fontFamily: 'original' }), '')
})

const chrome = process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
test('publisher styles normalize, semantic sizes survive, and original styles restore', {
  skip: !existsSync(chrome) && 'Set CHROME_BIN to run browser typography checks',
}, () => {
  const directory = mkdtempSync(join(tmpdir(), 'verso-typography-'))
  try {
    const html = `<!doctype html><meta charset="utf-8">
      <style>
        .book-a { font: 12px Arial; line-height: 3; }
        .book-a p, .book-a span { font-size: 1.4em !important; font-family: Arial !important; }
        .book-b { font: 30px Georgia; }
        .book-b p { font-size: 26px; line-height: 2; letter-spacing: 5px; }
        .book-b span { font-size: 0.6em; }
        h2 { font-size: 50px; }
      </style><style id="reader-style"></style>
      <body><div class="book-a"><p><span>正文甲</span></p></div>
      <div class="book-b"><p style="font-size: 28px"><span>正文乙</span></p></div>
      <h2><span>标题</span></h2><p><sup><span>注</span></sup></p>
      <pre><code><span>code</span></code></pre>
      <svg><text style="font-size: 9px">diagram</text></svg>
      <script type="module">
        const cssString = ${cssString.toString()};
        ${typographyCSS.toString()}
        const settings = ${JSON.stringify(settings)};
        const style = document.getElementById('reader-style');
        const computed = selector => getComputedStyle(document.querySelector(selector));
        const check = (condition, message) => { if (!condition) throw Error(message); };
        try {
          const original = computed('.book-b p').fontSize;
          for (const fontSize of [18, 24]) {
            style.textContent = typographyCSS({ ...settings, fontSize });
            for (const selector of ['.book-a p', '.book-a span', '.book-b p', '.book-b span']) {
              check(computed(selector).fontSize === fontSize + 'px', selector + ' size');
              check(computed(selector).fontFamily === computed('body').fontFamily, selector + ' font');
              check(Math.abs(parseFloat(computed(selector).lineHeight) - fontSize * 1.65) < 0.01, selector + ' line');
            }
            check(computed('h2 span').fontSize === fontSize * 1.5 + 'px', 'heading');
            check(computed('sup span').fontSize === fontSize * 0.75 + 'px', 'superscript');
            check(computed('code span').fontFamily === 'monospace', 'code');
            check(computed('svg text').fontSize === '9px', 'SVG');
          }
          style.textContent = typographyCSS({ ...settings, fontFamily: 'local:Times New Roman' });
          check(computed('.book-b span').fontFamily.includes('Times New Roman'), 'local font');
          style.textContent = typographyCSS({ ...settings, fontFamily: 'original' });
          check(computed('.book-b p').fontSize === original, 'original restored');
          document.body.dataset.result = 'passed';
        } catch (error) { document.body.dataset.result = error.message; }
      </script>`
    const file = join(directory, 'test.html')
    writeFileSync(file, html)
    const result = spawnSync(chrome, ['--headless', '--disable-gpu', '--no-first-run',
      `--user-data-dir=${join(directory, 'profile')}`, '--dump-dom', `file://${file}`],
    { encoding: 'utf8', timeout: 10000, maxBuffer: 1024 * 1024 })
    assert.ifError(result.error)
    assert.equal(result.status, 0, result.stderr)
    assert.match(result.stdout, /data-result="passed"/, result.stdout)
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
})
