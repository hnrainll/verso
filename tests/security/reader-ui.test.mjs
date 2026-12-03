import assert from 'node:assert/strict'
import { test } from 'node:test'
import { existsSync, mkdtempSync, readFileSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'

const read = name => readFileSync(new URL(`../../src/${name}`, import.meta.url), 'utf8')
// Render the same Rust template used by the production CSS endpoint.
function tokens() {
  const source = read('ui.rs')
  const values = new Map([...source.matchAll(/pub const (\w+): (?:u32|f32) = (0x[\da-f]+|[\d.]+);/g)].map(([, key, value]) => [key, Number(value)]))
  const template = JSON.parse(source.match(/format!\(\s*(":root\{(?:[^"\\]|\\.)*")/s)[1])
  return template.replace(/\{([A-Z_]+)(:06x)?\}/g, (_, key, hex) => hex ? values.get(key).toString(16).padStart(6, '0') : values.get(key))
    .replaceAll('{{', '{').replaceAll('}}', '}')
}
const chrome = process.env.CHROME_BIN || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
test('production UI fits Aa controls, preserves canvas on immersion, and keeps default scope separate', {
  skip: !existsSync(chrome) && 'Set CHROME_BIN to run UI checks',
}, () => {
  const root = mkdtempSync(join(tmpdir(), 'verso-ui-'))
  try {
    const module = read('reader-settings.mjs').replaceAll('export ', '')
    const script = `${module}
      const check=(condition,message)=>{if(!condition)throw Error(message)};
      try {
        let overrides={}, theme='light'; const patches=[];
        const root=document.getElementById('appearance-popover');root.classList.add('open');
        document.body.classList.add('chrome-visible');
        let panel;
        const render=()=>panel.render({defaults:factorySettings,overrides,effective:{...factorySettings,...overrides,theme}});
        panel=createSettingsPanel(root,{defaultsMode:false,fonts:['Arial'],onPatch:patch=>{
          patches.push(patch);for(const [key,value] of Object.entries(patch)){if(value===null)delete overrides[key];else overrides[key]=value}render();
        },onTheme:value=>{theme=value;render()}});
        render();
        check(root.getBoundingClientRect().width===360,'popover width');
        check(factorySettings.spread==='double','double-page default');
        check(root.querySelector('[data-key="spread"] [data-value="double"]').getAttribute('aria-pressed')==='true','double-page selected initially');
        check(resolveSettings({...factorySettings,spread:'auto'},{}).spread==='double','legacy auto layout');
        check(resolveSettings(factorySettings,{spread:'none'}).spread==='none','single-page override preserved');
        check(getComputedStyle(root).backdropFilter==='none','no backdrop blur');
        const size=document.getElementById('setting-textSize');
        check(size.getBoundingClientRect().width>=24,'size field is visible');
        const box=size.closest('.settings-value').getBoundingClientRect();
        for(const control of size.closest('.settings-value').querySelectorAll('button,input,select')){
          const r=control.getBoundingClientRect();check(r.left>=box.left-1&&r.right<=box.right+1,'stepper overflow');
        }
        size.parentElement.querySelector('button:last-child').click();
        check(patches.at(-1).textSize.value===105,'size stepper commits');
        check(root.querySelectorAll('.settings-theme').length===4,'theme previews');
        root.querySelector('.preview-dark').click();
        check(theme==='dark'&&!Object.hasOwn(overrides,'theme'),'theme is global');
        check(document.getElementById('setting-spread').querySelectorAll('button').length===2,'only single and double layouts');
        root.querySelector('[data-value="double"]').click();
        check(overrides.spread==='double','explicit double layout');
        const advanced=root.querySelector('details');
        check(advanced&&!advanced.open&&advanced.contains(document.getElementById('setting-contentWidth')),'advanced settings accessible');
        advanced.open=true;
        check(document.getElementById('setting-contentWidth').getBoundingClientRect().width>0,'advanced values visible');
        const canvas=document.getElementById('reader');const before=JSON.stringify(canvas.getBoundingClientRect().toJSON());
        check(canvas.getBoundingClientRect().top===innerHeight-canvas.getBoundingClientRect().bottom,'equal reserved top and bottom margins');
        const toolbar=document.getElementById('progress-controls');
        const topToolbar=document.getElementById('reading-toolbar');
        const status=document.getElementById('reading-status');
        const statusBefore=JSON.stringify(status.getBoundingClientRect().toJSON());
        check(!status.querySelector('button,input,select,[role="slider"]'),'status is read-only');
        check(toolbar.getBoundingClientRect().top>=canvas.getBoundingClientRect().bottom-1,'toolbar below canvas');
        check(status.getBoundingClientRect().top>=toolbar.getBoundingClientRect().bottom-1,'status below controls');
        check(root.getBoundingClientRect().top>=topToolbar.getBoundingClientRect().bottom+4,'appearance anchored below top toolbar');
        check(topToolbar.contains(document.getElementById('btn-appearance')),'appearance belongs to top toolbar');
        check(!document.getElementById('btn-open')&&!document.getElementById('btn-hide-chrome'),'no open-file or separate immersion controls');
        check(document.getElementById('btn-toc').parentElement===document.getElementById('btn-notes').parentElement,'contents and highlights grouped together');
        check(!document.getElementById('reader-footer').querySelector('.reading-tools'),'footer only contains progress controls');
        document.body.classList.remove('chrome-visible');
        check(JSON.stringify(canvas.getBoundingClientRect().toJSON())===before,'immersion changes layout');
        check(getComputedStyle(status).visibility==='hidden'&&getComputedStyle(toolbar).visibility==='hidden'&&getComputedStyle(topToolbar).visibility==='hidden','top and bottom hide together');
        check(JSON.stringify(status.getBoundingClientRect().toJSON())===statusBefore,'status position remains stable');
        document.body.classList.add('native-toolbar');
        check(canvas.getBoundingClientRect().top===0,'native toolbar does not duplicate web toolbar');
        check(innerHeight-canvas.getBoundingClientRect().bottom===50,'footer matches the external native toolbar height');
        check(getComputedStyle(document.querySelector('.topbar')).display==='none','duplicate toolbar hidden');
        document.body.classList.add('preferences-mode');
        panel=createSettingsPanel(root,{defaultsMode:true,fonts:[],onPatch:()=>{}});
        panel.render({effective:factorySettings,overrides:{},defaults:factorySettings});
        check(getComputedStyle(document.body).backgroundColor==='rgb(255, 255, 255)','default window is white');
        check(!root.querySelector('.settings-inherit'),'no per-book controls in defaults');
        check(getComputedStyle(root.querySelector('.settings-group')).borderTopWidth==='0px','no grouped cards');
        check(document.documentElement.scrollWidth<=innerWidth,'horizontal overflow');
        check(getComputedStyle(document.body).overflowY==='auto','scrolling remains available');
        check(getComputedStyle(document.body).scrollbarWidth==='none','scrollbar hidden');
        document.body.dataset.result='passed';
      }catch(error){document.body.dataset.result=error.message;}`
    const html = read('reader.html')
      .replace('<link rel="stylesheet" href="/ui-tokens.css">', `<style>${tokens()}</style>`)
      .replace('<link rel="stylesheet" href="/reader.css">', `<style>${read('reader.css')}</style>`)
      .replace('<script type="module" src="/reader.mjs"></script>', `<script type="module">${script}</script>`)
    const file=join(root,'ui.html');writeFileSync(file,html)
    const result=spawnSync(chrome,['--headless','--disable-gpu','--no-first-run',`--user-data-dir=${join(root,'profile')}`,'--window-size=620,780','--dump-dom',`file://${file}`],{encoding:'utf8',timeout:10000,maxBuffer:1024*1024})
    assert.ifError(result.error)
    assert.equal(result.status,0,result.stderr)
    assert.match(result.stdout,/data-result="passed"/,result.stdout.match(/data-result="[^"]*"/)?.[0]||result.stdout)
  } finally { rmSync(root,{recursive:true,force:true}) }
})
