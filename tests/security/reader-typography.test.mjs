import assert from 'node:assert/strict'
import { test } from 'node:test'
import { existsSync, mkdtempSync, writeFileSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { cssString } from '../../src/reader-typography.mjs'
import { factorySettings, resolveSettings } from '../../src/reader-settings.mjs'

test('font names remain one CSS string and explicit publisher choices override defaults', () => {
  const name = '字体"; color:red; } </style>\\\n'
  const escaped = cssString(name)
  assert.equal(escaped.slice(1, -1).replace(/\\([0-9a-f]+) /g,
    (_, hex) => String.fromCodePoint(parseInt(hex, 16))), name)
  assert.ok(!escaped.includes('</style>'))
  assert.equal(resolveSettings({ ...factorySettings, fontFamily: 'serif' }, { fontFamily: 'original' }).fontFamily, 'original')
})

const chrome = process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
test('mixed inline fonts, original heading ratios, independent spacing, restore, and panel scope', {
  skip: !existsSync(chrome) && 'Set CHROME_BIN to run browser typography checks',
}, () => {
  const directory = mkdtempSync(join(tmpdir(), 'verso-typography-'))
  try {
    const typography = readFileSync(new URL('../../src/reader-typography.mjs', import.meta.url), 'utf8').replaceAll('export ', '')
    const controls = readFileSync(new URL('../../src/reader-settings.mjs', import.meta.url), 'utf8').replaceAll('export ', '')
    const html = `<!doctype html><meta charset="utf-8"><style>
      body { font-size:16px; line-height:1.5; }
      .book { color:black; background:white; }
    </style><body>
      <main class="book">
        <h1><span id="section" style="font-size:16px;font-family:Arial">Section</span></h1>
        <h1><span id="title" style="font-size:22px;font-family:Georgia">Title</span></h1>
        <p><span id="body" style="font-size:16px !important;font-family:Arial !important">A long paragraph of ordinary body text, defining the dominant body size.</span></p>
        <p><span id="quote" style="font-size:16px;font-family:Georgia">Quote</span><sup id="note" style="font-size:9px">1</sup></p>
        <pre><code id="code" style="font-family:monospace">code</code></pre>
        <svg><text id="diagram" style="font-size:9px">diagram</text></svg>
      </main><div id="panel"></div><div id="preferences"></div>
      <script type="module">
        ${typography}
        ${controls}
        const defaults = { ...factorySettings, pageColors:'original' };
        const palette = {bg:'#161618',ink:'#eeeeee',link:'#88bbff'};
        const el = id => document.getElementById(id);
        const computed = id => getComputedStyle(el(id));
        const size = id => parseFloat(computed(id).fontSize);
        const check = (condition, message) => { if (!condition) throw Error(message); };
        try {
          const originalStyle = el('body').style.cssText;
          const originalFont = computed('body').fontFamily;
          const originalNote = size('note');
          const state = applyTypography(document, defaults, palette);
          check(state.baseline === 16, 'dominant body size');
          applyTypography(document, {...defaults,textSize:{mode:'scale',value:125}},palette);
          check(size('body') === 20 && size('title') === 27.5 && size('section') === 20, 'scale preserves original heading distinction');
          check(computed('body').fontFamily === originalFont && computed('quote').fontFamily !== originalFont, 'mixed fonts retained');
          check(Math.abs(size('note') - originalNote*1.25)<0.01, 'footnote scales');
          check(size('diagram') === 9, 'SVG untouched');
          applyTypography(document, {...defaults,lineHeight:1.8},palette);
          check(size('body') === 16 && computed('body').fontFamily === originalFont, 'spacing independent');
          check(Math.abs(parseFloat(computed('body').lineHeight)-28.8)<0.01, 'custom line height');
          for (const value of [18,24,18]) {
            applyTypography(document,{...defaults,fontFamily:'local:Times New Roman',textSize:{mode:'absolute',value}},palette);
            check(size('body') === value, 'absolute body');
            check(Math.abs(size('title')-value*22/16)<0.01 && size('section') === value, 'original title ratio');
            check(computed('body').fontFamily.includes('Times New Roman'), 'inline important font replaced');
            check(computed('code').fontFamily === 'monospace', 'code font retained');
          }
          applyTypography(document,{...defaults,pageColors:'theme'},palette);
          check(computed('body').color === 'rgb(238, 238, 238)', 'theme foreground');
          applyTypography(document,defaults,palette);
          check(size('body') === 16 && size('title') === 22 && size('section') === 16, 'original sizes restored');
          check(el('body').style.cssText === originalStyle, 'inline important restored');
          check(computed('body').fontFamily === originalFont, 'original font restored');
          const patches=[];
          const panel=createSettingsPanel(el('panel'),{defaultsMode:false,fonts:['Arial','Georgia'],onPatch:p=>patches.push(p)});
          panel.render({effective:defaults,overrides:{fontFamily:'original'},defaults});
          check(el('panel').querySelector('[data-key="fontFamily"] .settings-source').textContent==='本书设置','source badge');
          el('panel').querySelector('[data-key="fontFamily"] .settings-inherit').click();
          check(patches.at(-1).fontFamily===null,'per field inheritance');
          const font=el('panel').querySelector('[data-key="fontFamily"] select');
          font.value='serif';font.dispatchEvent(new Event('change'));
          check(patches.at(-1).fontFamily==='serif','local patch');
          el('panel').querySelector('.settings-actions button:last-child').click();
          check(patches.at(-1).fontFamily==='original' && patches.at(-1).pageColors==='original' && !('contentWidth' in patches.at(-1)),'publisher action scope');
          const prefs=createSettingsPanel(el('preferences'),{defaultsMode:true,fonts:[],onPatch:p=>patches.push(p)});
          prefs.render({effective:defaults,overrides:{},defaults});
          check(!el('preferences').querySelector('.settings-inherit') && el('preferences').querySelector('[data-key="theme"]'),'independent default editor');
          panel.render({effective:defaults,overrides:{},defaults,fixedLayout:true});
          check(el('panel').querySelector('[data-key="fontFamily"]').hidden,'fixed layout controls hidden');
          document.body.dataset.result='passed';
        } catch(error) { document.body.dataset.result=error.message; }
      </script>`
    const file = join(directory, 'test.html')
    writeFileSync(file, html)
    const result = spawnSync(chrome, ['--headless', '--disable-gpu', '--no-first-run',
      `--user-data-dir=${join(directory, 'profile')}`, '--dump-dom', `file://${file}`],
    { encoding: 'utf8', timeout: 10000, maxBuffer: 1024 * 1024 })
    assert.ifError(result.error)
    assert.equal(result.status, 0, result.stderr)
    assert.match(result.stdout, /data-result="passed"/, result.stdout.match(/data-result="[^"]*"/)?.[0] || result.stdout)
  } finally { rmSync(directory, { recursive: true, force: true }) }
})
