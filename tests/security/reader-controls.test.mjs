import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createReaderControls } from '../../src/reader-controls.mjs'

function harness() {
  let busy = false
  const changes = []
  const controls = createReaderControls({
    onChange: value => changes.push(value), isBusy: () => busy,
  })
  return { controls, changes, busy: value => { busy = value } }
}

test('explicitly opened tools remain pinned when the pointer leaves', () => {
  const { controls } = harness()
  controls.pointer(true)
  controls.show({ pin: true })
  controls.pointer(false)
  assert.equal(controls.visible, true)
})

test('active settings, selection, or dragging prevent automatic hiding', () => {
  const { controls, busy } = harness()
  controls.pointer(true)
  busy(true)
  controls.pointer(false)
  assert.equal(controls.visible, true)
  busy(false)
  controls.pointer(false)
  assert.equal(controls.visible, false)
})

test('a click to show the toolbar exits immersion and subsequent pointer movement cannot hide it', () => {
  const { controls } = harness()
  controls.show({ pin: true })
  controls.toggle()
  assert.equal(controls.visible, false)
  controls.toggle()
  controls.pointer(false)
  assert.equal(controls.visible, true)
})

test('reading starts clean and edge reveals hide immediately when the pointer leaves', () => {
  const { controls, changes } = harness()
  assert.equal(controls.visible, false)
  controls.pointer(true)
  assert.equal(controls.visible, true)
  controls.pointer(false)
  assert.equal(controls.visible, false)
  controls.pointer(false)
  assert.deepEqual(changes, [true, false])
  controls.pointer(true)
  assert.equal(controls.visible, true)
})
