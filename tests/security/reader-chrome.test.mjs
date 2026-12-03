import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createReaderChrome } from '../../src/reader-chrome.mjs'

function harness() {
  let busy = false
  const changes = []
  const chrome = createReaderChrome({
    onChange: value => changes.push(value), isBusy: () => busy,
  })
  return { chrome, changes, busy: value => { busy = value } }
}

test('explicitly opened tools remain pinned when the pointer leaves', () => {
  const { chrome } = harness()
  chrome.pointer(true)
  chrome.show({ pin: true })
  chrome.pointer(false)
  assert.equal(chrome.visible, true)
})

test('active settings, selection, or dragging prevent automatic hiding', () => {
  const { chrome, busy } = harness()
  chrome.pointer(true)
  busy(true)
  chrome.pointer(false)
  assert.equal(chrome.visible, true)
  busy(false)
  chrome.pointer(false)
  assert.equal(chrome.visible, false)
})

test('a click to show the toolbar exits immersion and subsequent pointer movement cannot hide it', () => {
  const { chrome } = harness()
  chrome.show({ pin: true })
  chrome.toggle()
  assert.equal(chrome.visible, false)
  chrome.toggle()
  chrome.pointer(false)
  assert.equal(chrome.visible, true)
})

test('reading starts clean and edge reveals hide immediately when the pointer leaves', () => {
  const { chrome, changes } = harness()
  assert.equal(chrome.visible, false)
  chrome.pointer(true)
  assert.equal(chrome.visible, true)
  chrome.pointer(false)
  assert.equal(chrome.visible, false)
  chrome.pointer(false)
  assert.deepEqual(changes, [true, false])
  chrome.pointer(true)
  assert.equal(chrome.visible, true)
})
