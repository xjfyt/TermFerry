import assert from 'node:assert/strict'
import test from 'node:test'
import { cursorKey, functionKeys, isShortcutKey, modifiedKey, needsPasteConfirmation } from '../src/terminal-keys.ts'
import { visibleText } from '../src/terminal-touch.ts'

test('F1 through F12 use xterm sequences and accept touch modifiers', () => {
  assert.deepEqual(functionKeys, [
    '\x1bOP', '\x1bOQ', '\x1bOR', '\x1bOS',
    ...[15, 17, 18, 19, 20, 21, 23, 24].map(n => '\x1b[' + n + '~')
  ])
  for (const key of functionKeys) assert.equal(isShortcutKey(key), true)
  assert.equal(modifiedKey(functionKeys[0], true, false), '\x1b[1;5P')
  assert.equal(modifiedKey(functionKeys[4], false, true), '\x1b[15;3~')
  assert.equal(modifiedKey(functionKeys[11], true, true), '\x1b[24;7~')
  assert.equal(isShortcutKey('\x1b[1;2R'), false)
})

test('cursor keys follow DECCKM and encode modifiers in CSI form', () => {
  assert.equal(cursorKey('D', false), '\x1b[D')
  assert.equal(cursorKey('D', true), '\x1bOD')
  assert.equal(modifiedKey(cursorKey('B', true), true, false), '\x1b[1;5B')
  assert.equal(modifiedKey(cursorKey('H', false), false, true), '\x1b[1;3H')
  assert.equal(modifiedKey('\x1b[5~', true, true), '\x1b[5;7~')
  assert.equal(isShortcutKey('\x1b[Z'), true)
  assert.equal(modifiedKey('\x1b[Z', true, false), '\x1b[Z')
  assert.equal(modifiedKey('\x1b[2~', false, true), '\x1b[2;3~')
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

test('long press selects one logical line and ignores off-screen history', () => {
  const lines=['old','start','🔑 测试 ','details','end','   ','future']
  const term={rows:5,buffer:{active:{viewportY:1,getLine:i=>({
    isWrapped:i===3,translateToString:trim=>trim?lines[i].trimEnd():lines[i]
  })}}}
  const text='start\n🔑 测试 details\nend'
  for (const row of [1,2]) {
    const result=visibleText(term,row)
    assert.equal(result.text,text)
    assert.equal(text.slice(result.from,result.to),'🔑 测试 details')
  }
  assert.deepEqual(visibleText(term),{text,from:0,to:text.length})
  assert.deepEqual(visibleText(term,4),{text,from:0,to:text.length})
})
