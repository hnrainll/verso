// Offline failure-path tests; only candidate Rust/JS validation is stubbed here.

import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

import * as vendor from '../../scripts/foliate-vendor.mjs'

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..')

function makeFixture(t) {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'verso-vendor-test-'))
  t.after(() => fs.rmSync(temp, { recursive: true, force: true }))

  const root = path.join(temp, 'repo')
  const upstreamDir = path.join(temp, 'upstream')
  fs.mkdirSync(upstreamDir, { recursive: true })

  const git = (...args) =>
    execFileSync('git', ['-C', upstreamDir, ...args], { encoding: 'utf8' }).trim()

  const commitUpstream = () => {
    git('add', '.')
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-q', '-m', 'fixture')
    return git('rev-parse', 'HEAD')
  }

  git('init', '-q')
  fs.writeFileSync(path.join(upstreamDir, 'engine.js'), 'export const safe = false\n')
  fs.writeFileSync(path.join(upstreamDir, 'version.js'), 'v1\n')
  const commit = commitUpstream()

  fs.mkdirSync(path.join(root, 'foliate-js'), { recursive: true })
  fs.mkdirSync(path.join(root, 'scripts'), { recursive: true })
  const patchesDir = path.join(root, 'patches/foliate-js')
  fs.mkdirSync(patchesDir, { recursive: true })

  fs.writeFileSync(path.join(root, 'scripts/foliate-js-files.txt'), 'engine.js\nversion.js\n')
  fs.writeFileSync(path.join(patchesDir, 'series'), '0001-safe.patch\n')
  const patchPath = path.join(patchesDir, '0001-safe.patch')
  fs.writeFileSync(
    patchPath,
    [
      '--- a/engine.js',
      '+++ b/engine.js',
      '@@ -1 +1 @@',
      '-export const safe = false',
      '+export const safe = true',
      '',
    ].join('\n')
  )
  fs.writeFileSync(path.join(root, 'foliate-js/engine.js'), 'export const safe = true\n')
  fs.writeFileSync(path.join(root, 'foliate-js/version.js'), 'v1\n')

  const upstream = {
    repo: upstreamDir,
    commit,
    date: git('show', '-s', '--format=%cs', 'HEAD'),
    subject: 'fixture',
  }
  const lock = vendor.manifest(root, path.join(root, 'foliate-js'), upstream)
  const writeLock = nextLock => {
    fs.writeFileSync(path.join(root, 'scripts/foliate-js-lock.json'), vendor.stableJson(nextLock))
    fs.writeFileSync(
      path.join(root, 'scripts/foliate-js-upstream.txt'),
      vendor.metadataText(nextLock.upstream, nextLock.patches)
    )
  }
  writeLock(lock)

  const prevRepoEnv = process.env.FOLIATE_JS_REPO
  process.env.FOLIATE_JS_REPO = upstreamDir
  t.after(() => {
    if (prevRepoEnv === undefined) delete process.env.FOLIATE_JS_REPO
    else process.env.FOLIATE_JS_REPO = prevRepoEnv
  })

  const installedState = () => {
    const out = {}
    for (const dir of ['foliate-js', 'scripts']) {
      const base = path.join(root, dir)
      const walk = current => {
        for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
          const full = path.join(current, entry.name)
          if (entry.isDirectory()) walk(full)
          else if (entry.isFile()) {
            out[path.relative(root, full).split(path.sep).join('/')] = fs.readFileSync(full)
          }
        }
      }
      walk(base)
    }
    return out
  }

  return { temp, root, upstreamDir, patchPath, lock, writeLock, commitUpstream, installedState, git }
}

test('verify reconstructs without replacing files', t => {
  const { root, installedState } = makeFixture(t)
  const before = installedState()
  let validated = 0
  vendor.execute(root, 'verify', null, { validate: () => { validated++ } })
  assert.equal(validated, 1)
  assert.deepEqual(installedState(), before)
})

test('update pins new commit after validation', t => {
  const { root, upstreamDir, commitUpstream } = makeFixture(t)
  fs.writeFileSync(path.join(upstreamDir, 'version.js'), 'v2\n')
  const newCommit = commitUpstream()
  let validated = 0
  vendor.execute(root, 'update', newCommit, { validate: () => { validated++ } })
  assert.equal(validated, 1)
  assert.equal(vendor.readLock(root).upstream.commit, newCommit)
  assert.equal(fs.readFileSync(path.join(root, 'foliate-js/version.js'), 'utf8'), 'v2\n')
  vendor.checkLocal(root, vendor.readLock(root))
})

test('patch conflict preserves vendor and metadata', t => {
  const { root, upstreamDir, commitUpstream, installedState } = makeFixture(t)
  fs.writeFileSync(path.join(upstreamDir, 'engine.js'), 'export const safe = true\n')
  const newCommit = commitUpstream()
  const before = installedState()
  let validated = 0
  assert.throws(
    () => vendor.execute(root, 'update', newCommit, { validate: () => { validated++ } }),
    /Patch failed: 0001-safe\.patch/
  )
  assert.equal(validated, 0)
  assert.deepEqual(installedState(), before)
})

test('failed regression preserves vendor and metadata', t => {
  const { root, installedState } = makeFixture(t)
  const before = installedState()
  assert.throws(
    () => vendor.execute(root, 'update', null, {
      validate: () => { throw new vendor.VendorError('regression failed') },
    }),
    /regression failed/
  )
  assert.deepEqual(installedState(), before)
})

test('unrecorded edit blocks update before fetch', t => {
  const { root, installedState } = makeFixture(t)
  fs.writeFileSync(path.join(root, 'foliate-js/engine.js'), 'unrecorded edit\n')
  const before = installedState()
  let prepared = 0
  assert.throws(
    () => vendor.execute(root, 'update', null, {
      prepare: () => { prepared++; throw new Error('should not be called') },
    }),
    /Unrecorded vendor changes/
  )
  assert.equal(prepared, 0)
  assert.deepEqual(installedState(), before)
})

test('patch edit blocks verify but can be applied by update', t => {
  const { root, patchPath } = makeFixture(t)
  fs.writeFileSync(
    patchPath,
    fs.readFileSync(patchPath, 'utf8').replace('safe = true', 'safe = 1')
  )
  assert.throws(() => vendor.execute(root, 'verify'), /checksum mismatch/)
  vendor.execute(root, 'update', null, { validate: () => {} })
  assert.equal(fs.readFileSync(path.join(root, 'foliate-js/engine.js'), 'utf8'), 'export const safe = 1\n')
})

test('verify detects drift even if file hash was updated', t => {
  const { root, lock, writeLock } = makeFixture(t)
  fs.writeFileSync(path.join(root, 'foliate-js/engine.js'), 'unrecorded edit\n')
  writeLock(vendor.manifest(root, path.join(root, 'foliate-js'), lock.upstream))
  assert.throws(() => vendor.execute(root, 'verify'), /Reconstructed upstream/)
})

test('series rejects unlisted and duplicate patches', t => {
  const { root, patchPath } = makeFixture(t)
  const extra = path.join(path.dirname(patchPath), '0002-forgotten.patch')
  fs.writeFileSync(extra, fs.readFileSync(patchPath))
  assert.throws(() => vendor.patchFiles(root), /missing from series/)
  fs.unlinkSync(extra)
  fs.writeFileSync(
    path.join(path.dirname(patchPath), 'series'),
    '0001-safe.patch\n0001-safe.patch\n'
  )
  assert.throws(() => vendor.patchFiles(root), /Duplicate/)
})

test('patch cannot modify files outside the source list', t => {
  const { root, patchPath, installedState } = makeFixture(t)
  fs.writeFileSync(
    patchPath,
    fs.readFileSync(patchPath, 'utf8').replaceAll('engine.js', 'outside.js')
  )
  const before = installedState()
  assert.throws(() => vendor.execute(root, 'update'), /outside the source file list/)
  assert.deepEqual(installedState(), before)
})

test('numstat parser reads a real Git modification patch', t => {
  const { patchPath } = makeFixture(t)
  const stats = execFileSync('git', ['apply', '--numstat', '-z', patchPath])
  assert.deepEqual(vendor.parseNumstatZ(stats), ['engine.js'])
  assert.throws(() => vendor.parseNumstatZ(Buffer.from('malformed\0')), /malformed numstat/)
})

for (const type of ['rename', 'copy']) {
  test(`update rejects a real Git ${type} patch before applying it`, t => {
    const { root, upstreamDir, patchPath, installedState, git } = makeFixture(t)
    if (type === 'rename') git('mv', 'engine.js', 'moved.js')
    else {
      fs.copyFileSync(path.join(upstreamDir, 'engine.js'), path.join(upstreamDir, 'moved.js'))
      git('add', 'moved.js')
    }
    fs.writeFileSync(patchPath,
      git('diff', '--cached', '--binary', '--find-renames', '--find-copies', '--find-copies-harder') + '\n')
    const summary = execFileSync('git', ['apply', '--summary', patchPath], { encoding: 'utf8' })
    assert.match(summary, new RegExp(`^ ${type} `, 'm'))
    // Real git apply output does not identify the operation or include its source.
    const stats = execFileSync('git', ['apply', '--numstat', '-z', patchPath])
    assert.deepEqual(vendor.parseNumstatZ(stats), ['moved.js'])
    const before = installedState()
    assert.throws(() => vendor.execute(root, 'update'), /unsupported rename\/copy/)
    assert.deepEqual(installedState(), before)
  })
}

test('validation-time edits block installation', t => {
  const { root, lock } = makeFixture(t)
  assert.throws(
    () => vendor.execute(root, 'update', null, {
      validate: () => {
        fs.writeFileSync(path.join(root, 'foliate-js/engine.js'), 'concurrent edit\n')
      },
    }),
    /Unrecorded vendor changes/
  )
  assert.equal(fs.readFileSync(path.join(root, 'foliate-js/engine.js'), 'utf8'), 'concurrent edit\n')
  assert.deepEqual(vendor.readLock(root), lock)
})

test('install failure rolls back vendor and metadata', t => {
  const { temp, root, lock, installedState } = makeFixture(t)
  const before = installedState()
  const stage = path.join(temp, 'stage')
  fs.mkdirSync(stage)
  fs.writeFileSync(path.join(stage, 'engine.js'), 'replacement\n')
  const lockPath = path.join(root, 'scripts/foliate-js-lock.json')
  const failLockRename = (from, to) => {
    if (path.basename(from) === 'new-lock.json' && to === lockPath) {
      throw new Error('injected write failure')
    }
    return fs.renameSync(from, to)
  }
  assert.throws(
    () => vendor.install(root, stage, lock, { renameSync: failLockRename }),
    /injected/
  )
  assert.deepEqual(installedState(), before)
})

test('repository foliate-js tree matches lock and patch checksums', () => {
  const lock = vendor.readLock(REPO_ROOT)
  vendor.checkLocal(REPO_ROOT, lock, { checkPatchHashes: !process.env.FOLIATE_JS_DIR })
})
