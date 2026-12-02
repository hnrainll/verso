import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { Worker } from 'node:worker_threads'
import test from 'node:test'

const directory = process.env.FOLIATE_JS_DIR
  || fileURLToPath(new URL('../../foliate-js/', import.meta.url))
const source = name => readFile(resolve(directory, name), 'utf8')

// Private parser helpers have no public exports. Execute the actual module body
// in a worker so a regression to a synchronous infinite loop can be terminated.
async function mobi(body) {
  const code = (await source('mobi.js')).replace(/^export /gm, '')
  await new Promise((resolve, reject) => {
    const worker = new Worker(`
      const { parentPort, workerData } = require('node:worker_threads')
      const assert = require('node:assert/strict')
      const AsyncFunction = Object.getPrototypeOf(async function(){}).constructor
      new AsyncFunction('assert', workerData.code + '\\n' + workerData.body)(assert)
        .then(() => parentPort.postMessage({ ok: true }))
        .catch(error => parentPort.postMessage({ error: error.stack }))
    `, { eval: true, workerData: { code, body } })
    const timeout = setTimeout(() => {
      worker.terminate()
      reject(new Error('MOBI parser exceeded 3 seconds (possible infinite loop)'))
    }, 3000)
    worker.once('message', result => {
      clearTimeout(timeout)
      worker.terminate()
      result.ok ? resolve() : reject(new Error(result.error))
    })
    worker.once('error', error => { clearTimeout(timeout); reject(error) })
    worker.once('exit', code => {
      clearTimeout(timeout)
      if (code !== 0) reject(new Error(`MOBI worker exited: ${code}`))
    })
  })
}

async function zipLoader(zip, limits = {}) {
  const code = await source('view.js')
  const start = code.indexOf('const SEARCH_PREFIX')
  const end = code.indexOf('const getFileEntries')
  assert.ok(start >= 0 && end > start, 'ZIP loader test seam changed; review upstream')
  // Override only budgets for streaming-output tests, avoiding large allocations.
  // All extraction and accounting code is used unchanged.
  let body = code.slice(start, end).replace(/await import\('\.\/vendor\/zip\.js'\)/, 'zip')
  for (const [name, key] of [['MAX_ZIP_ENTRY_BYTES', 'entry'], ['MAX_ZIP_TOTAL_BYTES', 'total']]) {
    body = body.replace(new RegExp(`const ${name} = ([^\\n]+)`),
      `const ${name} = limits.${key} ?? ($1)`)
  }
  const AsyncFunction = Object.getPrototypeOf(async function() {}).constructor
  return new AsyncFunction('zip', 'limits', body + '\nreturn makeZipLoader')(zip, limits)
}

const fakeZip = entries => ({
  configure() {},
  BlobReader: class {},
  ZipReader: class { async getEntries() { return entries } },
})
const streamedEntry = (name, chunks, declared = 0) => ({
  filename: name, uncompressedSize: declared,
  async getData(stream) {
    const writer = stream.getWriter()
    try {
      for (const chunk of chunks) await writer.write(chunk)
      await writer.close()
    } finally { writer.releaseLock() }
  },
})

test('MOBI variable integers reject truncation and decode valid values', async () => {
  await mobi(`
    assert.deepEqual(getVarLen(Uint8Array.of(0x81)), { value: 1, length: 1 })
    assert.deepEqual(getVarLen(Uint8Array.of(1, 0x80)), { value: 128, length: 2 })
    for (const input of [[], [0], [0,0,0,0]])
      assert.throws(() => getVarLen(Uint8Array.from(input)), /Truncated/)
  `)
})

test('MOBI truncated INDX fails promptly; valid empty tag data succeeds', async () => {
  await mobi(`
    const header = new ArrayBuffer(72), h = new DataView(header)
    new Uint8Array(header).set(new TextEncoder().encode('INDX'))
    h.setUint32(4,56); h.setUint32(24,1); h.setUint32(28,65001)
    new Uint8Array(header).set(new TextEncoder().encode('TAGX'),56)
    h.setUint32(60,16); h.setUint32(64,1)
    new Uint8Array(header).set([1,1,3,0],68)
    const record = new ArrayBuffer(63), r = new DataView(record)
    new Uint8Array(record).set(new TextEncoder().encode('INDX'))
    r.setUint32(20,54); r.setUint32(24,1); r.setUint16(58,60)
    new Uint8Array(record).set([0,3,0x82],60)
    const load = async i => i === 0 ? header : record
    await assert.rejects(getIndexData(0, load), /Truncated/)
    new Uint8Array(record)[62] = 0x80
    assert.equal((await getIndexData(0, load)).table.length, 1)
  `)
})

test('MOBI PalmDOC accepts literals and bounds decompressed output', async () => {
  await mobi(`
    assert.equal(new TextDecoder().decode(decompressPalmDOC(Uint8Array.of(65,66))), 'AB')
    const limited = new Function('MAX_MOBI_RECORD_DECOMPRESSED',
      'return ' + decompressPalmDOC.toString())(16)
    assert.throws(() => limited(new Uint8Array(17)), /decompressed size exceeds limit/)
  `)
})

test('MOBI HUFF accepts a literal dictionary and rejects zero-length codes', async () => {
  await mobi(`
    const huff = new ArrayBuffer(1304), h = new DataView(huff)
    new Uint8Array(huff).set(new TextEncoder().encode('HUFF'))
    h.setUint32(8,24); h.setUint32(12,1048)
    for (let i=0; i<256; i++) h.setUint32(24+i*4,0x81)
    const cdic = new ArrayBuffer(21), c = new DataView(cdic)
    new Uint8Array(cdic).set(new TextEncoder().encode('CDIC'))
    c.setUint32(4,16); c.setUint32(8,1); c.setUint32(12,0)
    c.setUint16(16,2); c.setUint16(18,0x8001); c.setUint8(20,65)
    const load = async i => i === 0 ? huff : cdic
    const decodeHuff = await huffcdic({ huffcdic:0, numHuffcdic:2 },load)
    assert.equal(new TextDecoder().decode(decodeHuff(Uint8Array.of(0))), 'AAAAAAAA')
    c.setUint16(18,1); c.setUint8(20,0)
    const cyclic = await huffcdic({ huffcdic:0, numHuffcdic:2 },load)
    assert.throws(() => cyclic(Uint8Array.of(0)), /recursion limit/)
    for (let i=0; i<256; i++) h.setUint32(24+i*4,0x80)
    const malformed = await huffcdic({ huffcdic:0, numHuffcdic:2 },load)
    assert.throws(() => malformed(Uint8Array.of(0)), /Invalid.*code length/)
  `)
})

test('ZIP rejects excessive declared entry counts, entry sizes and total sizes', async () => {
  for (const entries of [
    Array(20_001).fill({ filename:'x', uncompressedSize:0 }),
    [{ filename:'x', uncompressedSize:64*1024*1024+1 }],
    Array(9).fill({ filename:'x', uncompressedSize:64*1024*1024 }),
  ]) {
    const load = await zipLoader(fakeZip(entries))
    await assert.rejects(load(new Blob()), /limit|maximum/)
  }
})

test('ZIP counts actual streamed bytes even when declared size is false', async () => {
  const entry = streamedEntry('bomb', [new Uint8Array(8), new Uint8Array(9)])
  const make = await zipLoader(fakeZip([entry]), { entry:16, total:24 })
  const loader = await make(new Blob())
  await assert.rejects(loader.loadBlob('bomb'), /entry exceeds size limit/)
})

test('ZIP shares a total extraction budget across entries', async () => {
  const entries = ['a','b'].map(name => streamedEntry(name, [new Uint8Array(16)]))
  const make = await zipLoader(fakeZip(entries), { entry:16, total:24 })
  const loader = await make(new Blob())
  assert.equal((await loader.loadBlob('a')).size,16)
  await assert.rejects(loader.loadBlob('b'), /total decompressed output exceeds limit/)
})

test('ZIP extracts a normal archive using the bundled zip.js implementation', async () => {
  // A stored ZIP member, generated here without npm dependencies or fixture files.
  const name = Buffer.from('chapter.xhtml'), text = Buffer.from('<p>Hello</p>')
  let crc = 0xffffffff
  for (const byte of text) {
    crc ^= byte
    for (let i=0; i<8; i++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
  }
  crc = (crc ^ 0xffffffff) >>> 0
  const local = Buffer.alloc(30), central = Buffer.alloc(46), end = Buffer.alloc(22)
  local.writeUInt32LE(0x04034b50); local.writeUInt16LE(20,4)
  local.writeUInt32LE(crc,14); local.writeUInt32LE(text.length,18)
  local.writeUInt32LE(text.length,22); local.writeUInt16LE(name.length,26)
  central.writeUInt32LE(0x02014b50); central.writeUInt16LE(20,6)
  central.writeUInt32LE(crc,16); central.writeUInt32LE(text.length,20)
  central.writeUInt32LE(text.length,24); central.writeUInt16LE(name.length,28)
  end.writeUInt32LE(0x06054b50); end.writeUInt16LE(1,8); end.writeUInt16LE(1,10)
  end.writeUInt32LE(central.length+name.length,12)
  end.writeUInt32LE(local.length+name.length+text.length,16)
  const zip = await import(pathToFileURL(resolve(directory,'vendor/zip.js')).href)
  const make = await zipLoader(zip)
  const loader = await make(new Blob([local,name,text,central,name,end]))
  assert.equal(await loader.loadText('chapter.xhtml'),text.toString())
  assert.equal(loader.loadBlob('missing'),null)
})

test('PDF reports unsupported format without loading pdfjs', async () => {
  const code = await source('view.js')
  const start = code.indexOf('const isPDF =')
  const end = code.indexOf('class CursorAutohider')
  assert.ok(start >= 0 && end > start, 'makeBook PDF test seam changed; review upstream')
  const snippet = code.slice(start, end).replace(/^export /gm, '')
  const AsyncFunction = Object.getPrototypeOf(async function() {}).constructor
  const makeBook = await new AsyncFunction(
    'const isZip = async () => false\n' + snippet + '\nreturn makeBook'
  )()
  await assert.rejects(makeBook(new Blob(['%PDF-1.7\n'])), /PDF not supported/)
})
