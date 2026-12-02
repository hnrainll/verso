import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createReaderChrome } from '../../src/reader-chrome.mjs'

function harness() {
  let busy = false
  let sequence = 0
  const timers = new Map()
  const changes = []
  const chrome = createReaderChrome({
    onChange: value => changes.push(value), isBusy: () => busy,
    schedule: callback => { const id = ++sequence; timers.set(id, callback); return id },
    cancel: id => timers.delete(id),
  })
  return { chrome, changes, timers, busy: value => { busy = value },
    tick: () => { const callbacks = [...timers.values()]; timers.clear(); callbacks.forEach(callback => callback()) } }
}

test('normal reading and explicitly opened tools remain pinned', () => {
  const { chrome, timers, tick } = harness()
  chrome.show({ pin: true })
  chrome.pointer(false)
  assert.equal(timers.size, 0)
  tick()
  assert.equal(chrome.visible, true)
})

test('opening settings cancels a previously scheduled automatic hide', () => {
  const { chrome, timers, tick } = harness()
  chrome.hide()
  chrome.pointer(true)
  chrome.pointer(false)
  assert.equal(timers.size, 1)
  const staleCallback = [...timers.values()][0]
  chrome.show({ pin: true })
  assert.equal(timers.size, 0)
  tick()
  staleCallback()
  assert.equal(chrome.visible, true)
  // A queued callback must not hide a later temporary reveal either.
  chrome.hide()
  chrome.pointer(true)
  staleCallback()
  assert.equal(chrome.visible, true)
})

test('automatic hiding rechecks active settings, selection, or dragging when it fires', () => {
  const { chrome, busy, tick } = harness()
  chrome.hide()
  chrome.pointer(true)
  chrome.pointer(false)
  busy(true)
  tick()
  assert.equal(chrome.visible, true)
  busy(false)
  chrome.pointer(false)
  tick()
  assert.equal(chrome.visible, false)
})

test('showing an already visible toolbar also cancels the pending hide', () => {
  const { chrome, timers, tick } = harness()
  chrome.hide()
  chrome.pointer(true)
  chrome.pointer(false)
  assert.equal(timers.size, 1)
  chrome.show()
  assert.equal(timers.size, 0)
  tick()
  assert.equal(chrome.visible, true)
})

test('a click to show the toolbar exits immersion and subsequent pointer movement cannot hide it', () => {
  const { chrome, timers, tick } = harness()
  chrome.show({ pin: true })
  chrome.toggle()
  assert.equal(chrome.visible, false)
  chrome.toggle()
  chrome.pointer(false)
  assert.equal(timers.size, 0)
  tick()
  assert.equal(chrome.visible, true)
})

test('reading starts clean and edge reveals hide again together', () => {
  const { chrome, changes, tick } = harness()
  assert.equal(chrome.visible, false)
  chrome.pointer(true)
  assert.equal(chrome.visible, true)
  chrome.pointer(false)
  tick()
  assert.equal(chrome.visible, false)
  assert.deepEqual(changes, [true, false])
})
