import assert from 'node:assert/strict'
import { fork, spawnSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'

import { acquireLock } from '../../scripts/foliate-vendor.mjs'

function fixture(t) {
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'verso-lock-test-')))
  t.after(() => fs.rmSync(directory, { recursive: true, force: true }))
  return { directory, lock: path.join(directory, 'update.lock') }
}

function message(child, command) {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => finish(new Error('Lock process timed out')), 4000)
    const finish = (error, value) => {
      clearTimeout(timeout)
      child.off('message', receive)
      child.off('error', fail)
      child.off('exit', exit)
      error ? reject(error) : resolve(value)
    }
    const receive = value => finish(null, value)
    const fail = error => finish(error)
    const exit = code => finish(new Error(`Lock process exited: ${code}`))
    child.once('message', receive)
    child.once('error', fail)
    child.once('exit', exit)
    if (command) child.send(command, error => { if (error) fail(error) })
  })
}

async function lockProcess(t, lock) {
  const child = fork(fileURLToPath(new URL('./fixtures/lock-worker.mjs', import.meta.url)), [lock], {
    execArgv: [], stdio: ['ignore', 'ignore', 'inherit', 'ipc'],
  })
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit')
      child.kill()
      await exited
    }
  })
  assert.equal((await message(child)).status, 'ready')
  return child
}

test('independent processes contend for one completely published lock', async t => {
  const { lock } = fixture(t)
  const children = await Promise.all(Array.from({ length: 4 }, () => lockProcess(t, lock)))
  const results = await Promise.all(children.map(child => message(child, 'acquire')))
  assert.equal(results.filter(result => result.status === 'acquired').length, 1)
  assert.equal(results.filter(result => result.status === 'blocked').length, 3)
  const winner = results.findIndex(result => result.status === 'acquired')
  const owner = fs.readlinkSync(lock)
  assert.match(owner, new RegExp(`^${children[winner].pid}:[0-9a-f-]{36}$`))
  assert.equal((await message(children[winner], 'release')).status, 'released')
  assert.throws(() => fs.lstatSync(lock), { code: 'ENOENT' })
  const contender = children[(winner + 1) % children.length]
  assert.equal((await message(contender, 'acquire')).status, 'acquired')
  await message(contender, 'release')
})

test('empty or incomplete locks are never reclaimed by a contender', async t => {
  const { lock } = fixture(t)
  fs.writeFileSync(lock, '')
  const children = await Promise.all([lockProcess(t, lock), lockProcess(t, lock)])
  const results = await Promise.all(children.map(child => message(child, 'acquire')))
  assert.ok(results.every(result => result.status === 'blocked'))
  assert.equal(fs.readFileSync(lock, 'utf8'), '')
})

test('a stale lock is retained until the operator explicitly removes it', t => {
  const { lock } = fixture(t)
  const exited = spawnSync(process.execPath, ['-e', ''], { timeout: 4000 })
  assert.equal(exited.status, 0)
  const owner = `${exited.pid}:${randomUUID()}`
  fs.symlinkSync(owner, lock)
  assert.throws(() => acquireLock(lock), /stale foliate-js lock.*remove this lock manually/)
  assert.equal(fs.readlinkSync(lock), owner)
  fs.unlinkSync(lock)
  const release = acquireLock(lock)
  release()
  release()
})

test('a delayed release cannot delete a replacement process owner', async t => {
  const { lock } = fixture(t)
  const first = await lockProcess(t, lock)
  const second = await lockProcess(t, lock)
  assert.equal((await message(first, 'acquire')).status, 'acquired')
  // Simulate an operator replacing a lock while its old owner is still alive.
  fs.unlinkSync(lock)
  assert.equal((await message(second, 'acquire')).status, 'acquired')
  const replacement = fs.readlinkSync(lock)
  assert.equal((await message(first, 'release')).status, 'released')
  assert.equal(fs.readlinkSync(lock), replacement)
  assert.equal((await message(first, 'acquire')).status, 'blocked')
  await message(second, 'release')
})

test('normal CLI errors release the lock before exiting', t => {
  const { directory } = fixture(t)
  const scripts = path.join(directory, 'scripts')
  fs.mkdirSync(scripts)
  const cli = path.join(scripts, 'foliate-vendor.mjs')
  fs.copyFileSync(fileURLToPath(new URL('../../scripts/foliate-vendor.mjs', import.meta.url)), cli)
  fs.writeFileSync(path.join(scripts, 'foliate-js-lock.json'), 'invalid JSON')
  for (let attempt = 0; attempt < 2; attempt++) {
    const result = spawnSync(process.execPath, [cli, 'verify'], { encoding: 'utf8', timeout: 4000 })
    assert.equal(result.status, 1)
    assert.doesNotMatch(result.stderr, /another foliate-js/)
    assert.throws(() => fs.lstatSync(path.join(directory, 'target/foliate-js-update.lock')),
      { code: 'ENOENT' })
  }
})
