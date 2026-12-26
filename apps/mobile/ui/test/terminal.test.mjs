import assert from 'node:assert/strict'
import test from 'node:test'
import { cursorKey, modifiedKey, needsPasteConfirmation } from '../src/terminal-keys.ts'

test('cursor keys follow DECCKM and encode modifiers in CSI form', () => {
  assert.equal(cursorKey('D', false), '\x1b[D')
  assert.equal(cursorKey('D', true), '\x1bOD')
  assert.equal(modifiedKey(cursorKey('B', true), true, false), '\x1b[1;5B')
  assert.equal(modifiedKey(cursorKey('H', false), false, true), '\x1b[1;3H')
  assert.equal(modifiedKey('\x1b[5~', true, true), '\x1b[5;7~')
})

test('touch modifiers preserve composed characters and terminal replies', () => {
  assert.equal(modifiedKey('c', true, false), '\x03')
  assert.equal(modifiedKey('C', true, true), '\x1b\x03')
  assert.equal(modifiedKey('[', true, false), '\x1b')
  assert.equal(modifiedKey(' ', true, false), '\x00')
  assert.equal(modifiedKey('b', false, true), '\x1bb')
  for (const text of ['远程', '😀', '\x1b[1;2R', '\x1b[200~ls\x1b[201~'])
    assert.equal(modifiedKey(text, true, true), text)
})

test('pastes with separators or controls require confirmation', () => {
  for (const part of ['\n', '\r', '\t', '\x00', '\x1b[201~', '\x7f', '\x9b', '\u2028', '\u2029'])
    assert.equal(needsPasteConfirmation('ls' + part), true)
  assert.equal(needsPasteConfirmation('cd "远程 目录"'), false)
})
